//! Small pictures of 3D models for the assets. They are drawn by the processor, so a model that isn't in
//! the scene takes no graphics memory.

use egui::ColorImage;
use glam::{Mat3, Vec2, Vec3, vec2, vec3};

use crate::{mesh::Mesh, read_files::ReadModel, scene::Material};

/// How many pixels a picture is wide and high.
const SIZE: usize = 256;
/// Each pixel is the average of this many in a row and in a column.
const FINER: usize = 2;
/// The most triangles of one picture. Larger models use their simpler versions.
const MOST_TRIANGLES: usize = 150_000;
/// Images are read in this size at most.
const TEXTURE: u32 = 256;
/// Where it is seen from.
const FROM: Vec3 = vec3(0.55, 0.42, 1.0);
const LIGHT: Vec3 = vec3(0.35, 0.8, 0.6);

struct Texture {
    size: usize,
    pixels: Vec<u8>,
}

impl Texture {
    /// The color, in linear numbers, and the alpha.
    fn at(&self, uv: Vec2) -> (Vec3, f32) {
        let place = |part: f32| {
            let pixel = (part - part.floor()) * self.size as f32;
            (pixel as usize).min(self.size - 1)
        };
        let start = (place(uv.y) * self.size + place(uv.x)) * 4;
        let part = |index: usize| f32::from(self.pixels[start + index]) / 255.0;
        let color = vec3(part(0), part(1), part(2)).powf(2.2);
        (color, part(3))
    }
}

struct Canvas {
    /// How far towards the viewer each pixel is.
    depth: Vec<f32>,
    colors: Vec<Vec3>,
}

const WIDE: usize = SIZE * FINER;

impl Canvas {
    fn triangle(&mut self, corners: [Vec3; 3], mut color: impl FnMut([f32; 3]) -> Option<Vec3>) {
        let [a, b, c] = corners.map(Vec3::truncate);
        let area = (b - a).perp_dot(c - a);
        if area == 0.0 || !area.is_finite() {
            return;
        }
        let limit = |value: f32| value.clamp(0.0, WIDE as f32) as usize;
        let (low, high) = (a.min(b).min(c), a.max(b).max(c));
        for y in limit(low.y)..limit(high.y.ceil()) {
            for x in limit(low.x)..limit(high.x.ceil()) {
                let point = vec2(x as f32 + 0.5, y as f32 + 0.5);
                let parts = [
                    (b - point).perp_dot(c - point) / area,
                    (c - point).perp_dot(a - point) / area,
                    (a - point).perp_dot(b - point) / area,
                ];
                if parts.iter().any(|&part| part < 0.0) {
                    continue;
                }
                let depth = (0..3).map(|index| corners[index].z * parts[index]).sum();
                let place = y * WIDE + x;
                if depth > self.depth[place]
                    && let Some(color) = color(parts)
                {
                    self.depth[place] = depth;
                    self.colors[place] = color;
                }
            }
        }
    }

    fn finish(&self) -> ColorImage {
        let mut pixels = Vec::with_capacity(SIZE * SIZE * 4);
        for y in 0..SIZE {
            for x in 0..SIZE {
                let fine = (0..FINER * FINER)
                    .map(|n| (y * FINER + n / FINER) * WIDE + x * FINER + n % FINER);
                let hit: Vec<_> = fine.filter(|&n| self.depth[n].is_finite()).collect();
                let sum: Vec3 = hit.iter().map(|&n| self.colors[n]).sum();
                let color = (sum / hit.len().max(1) as f32).clamp(Vec3::ZERO, Vec3::ONE);
                let color = color.powf(1.0 / 2.2) * 255.0;
                let alpha = hit.len() * 255 / (FINER * FINER);
                pixels.extend(color.to_array().map(|part| part.round() as u8));
                pixels.push(alpha as u8);
            }
        }
        ColorImage::from_rgba_unmultiplied([SIZE; 2], &pixels)
    }
}

/// The triangles of a mesh, from a simpler version if it has more than `most`.
fn indices_of(mesh: &Mesh, most: usize) -> &[u32] {
    if mesh.indices.len() / 3 <= most {
        return &mesh.indices;
    }
    let mut simpler = mesh.lods.iter();
    let fits = simpler.find(|lod| lod.indices.len() / 3 <= most);
    fits.or(mesh.lods.last())
        .map_or(&mesh.indices, |lod| &lod.indices)
}

/// A picture of all pieces of a model as they are in its file. None if there is nothing to see.
pub fn draw(model: &ReadModel) -> Option<ColorImage> {
    let pieces = || model.pieces.iter().filter(|piece| !piece.coarser);
    let forward = FROM.normalize();
    let right = Vec3::Y.cross(forward).normalize();
    let turn = Mat3::from_cols(right, forward.cross(right), forward).transpose();
    let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for piece in pieces() {
        for point in &piece.look.outer_points {
            let point = turn * (*point + piece.position);
            (low, high) = (low.min(point), high.max(point));
        }
    }
    let width = (high - low).truncate().max_element();
    if !(width.is_finite() && width > 0.0) {
        return None;
    }
    let scale = WIDE as f32 * 0.92 / width;
    let middle = (low + high) / 2.0;
    let half = WIDE as f32 / 2.0;
    let to_canvas = |point: Vec3| {
        let point = (turn * point - middle) * scale;
        vec3(half + point.x, half - point.y, point.z)
    };
    let mut canvas = Canvas {
        depth: vec![f32::NEG_INFINITY; WIDE * WIDE],
        colors: vec![Vec3::ZERO; WIDE * WIDE],
    };
    let parts: usize = pieces().map(|piece| piece.look.meshes.len()).sum();
    let most = MOST_TRIANGLES / parts.max(1);
    let mut textures: Vec<Option<Texture>> = Vec::new();
    textures.resize_with(model.images.len(), || None);
    let light = LIGHT.normalize();
    for piece in pieces() {
        for (mesh, material) in &piece.look.meshes {
            let mesh = &model.meshes[*mesh];
            let material = material.unwrap_or(Material::plain([0.5; 3], 0.5));
            let image = material.images.color.filter(|_| !mesh.uvs.is_empty());
            let texture = image.and_then(|index| {
                let image = model.images.get(index)?;
                let known = textures[index].get_or_insert_with(|| {
                    let size = image.size().min(TEXTURE);
                    let level = (image.size() / size).ilog2() as usize;
                    Texture {
                        size: size as usize,
                        pixels: image.pixels(level),
                    }
                });
                Some(&*known)
            });
            for triangle in indices_of(mesh, most).as_chunks::<3>().0 {
                let corners = triangle.map(|index| mesh.vertices[index as usize]);
                let places = corners.map(|corner| Vec3::from(corner.position) + piece.position);
                let normals = corners.map(|corner| Vec3::from(corner.normal));
                canvas.triangle(places.map(to_canvas), |parts| {
                    let mix = |of: [Vec3; 3]| -> Vec3 {
                        (0..3).map(|index| of[index] * parts[index]).sum()
                    };
                    let mut color = material.color;
                    if let Some(texture) = texture {
                        let uvs = triangle.map(|index| Vec2::from(mesh.uvs[index as usize]));
                        let uv: Vec2 = (0..3).map(|index| uvs[index] * parts[index]).sum();
                        let (own, alpha) = texture.at(uv);
                        if alpha < material.images.cutoff {
                            return None;
                        }
                        color *= own;
                    }
                    let normal = mix(normals).normalize_or_zero();
                    // Seen from behind, it is lit from there too.
                    let normal = if normal.dot(forward) < 0.0 {
                        -normal
                    } else {
                        normal
                    };
                    let lit = 0.35 + 1.15 * normal.dot(light).max(0.0);
                    Some(color * lit + color * material.emission.min(1.0))
                });
            }
        }
    }
    Some(canvas.finish())
}

#[cfg(test)]
mod tests {
    use crate::{document::Library, model::tests::write_square};

    #[test]
    fn a_model_has_a_picture() {
        let path = write_square("picture", [0, 1, 2, 0, 2, 3]);
        let mut library = Library::new();
        let read = library.read_asset(&path).unwrap();
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        let picture = super::draw(&read).unwrap();
        let at = |x: usize, y: usize| picture.pixels()[y * super::SIZE + x];
        assert_eq!(at(0, 0).a(), 0);
        // Red is at the upper left of its image, and blue at the lower left.
        let [upper, lower] = [at(70, 90), at(70, 165)];
        assert!(upper.a() == 255 && upper.r() > upper.b(), "{upper:?}");
        assert!(lower.a() == 255 && lower.b() > lower.r(), "{lower:?}");
    }
}
