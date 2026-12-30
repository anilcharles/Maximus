//! Reading FBX files, with their images. The reading itself is done by ufbx.

use std::{collections::HashMap, path::Path, sync::Arc};

use glam::{Mat3, Mat4, Vec3, Vec4};
use image::{DynamicImage, RgbaImage, imageops};

use super::{Image, Model, NO_ANIMATIONS, ONE_LEVEL, Piece, coarser, level_of};
use crate::{
    mesh::Mesh,
    scene::{Images, Material},
    texture_cache::TextureCache,
};

/// Objects inside objects, more than any real file has.
const DEEPEST: u32 = 512;

const HIDDEN: &str = "Its hidden objects are left out.";
const MISSING_IMAGE: &str = "Some of its images weren't found or couldn't be read.";
const SEE_THROUGH: &str = "Its see-through parts are either solid or left out.";

type Notes = Vec<&'static str>;

fn note(notes: &mut Notes, text: &'static str) {
    if !notes.contains(&text) {
        notes.push(text);
    }
}

pub fn read(path: &Path, cache: Option<&TextureCache>) -> Result<Model, String> {
    // Whatever units and axes the file uses, the scene is in meters with y up.
    let options = ufbx::LoadOpts {
        target_axes: ufbx::CoordinateAxes::right_handed_y_up(),
        target_unit_meters: 1.0,
        generate_missing_normals: true,
        // Blender writes roughness and metal in places that are meant for something else.
        use_blender_pbr_material: true,
        node_depth_limit: DEEPEST,
        file_format: ufbx::FileFormat::Fbx,
        ..Default::default()
    };
    let data = std::fs::read(path).map_err(|error| error.to_string())?;
    let scene = ufbx::load_memory(&data, options).map_err(|error| error.description.to_string())?;
    let mut known = Known {
        folder: path.parent().unwrap_or(Path::new("")),
        images: Vec::new(),
        places: HashMap::new(),
        materials: HashMap::new(),
        cache,
        has_written: false,
        notes: Vec::new(),
    };
    let mut pieces = Vec::new();
    let roots: Vec<&ufbx::Node> = scene
        .root_node
        .children
        .iter()
        .map(|node| &**node)
        .collect();
    let simpler = coarser(roots.iter().map(|node| &*node.element.name));
    for (root, is_coarser) in roots.into_iter().zip(simpler) {
        // No scene has used them yet, so they don't have to be kept at all.
        if is_coarser {
            note(&mut known.notes, ONE_LEVEL);
            continue;
        }
        let position = matrix(&root.node_to_world).w_axis.truncate();
        let mut parts = Vec::new();
        let mut waiting = vec![root];
        while let Some(node) = waiting.pop() {
            if !node.visible {
                note(&mut known.notes, HIDDEN);
                continue;
            }
            waiting.extend(children(node, &mut known.notes));
            if let Some(mesh) = &node.mesh {
                let place = Mat4::from_translation(-position) * matrix(&node.geometry_to_world);
                known.parts(node, mesh, place, &mut parts)?;
            }
        }
        if !parts.is_empty() {
            pieces.push(Piece {
                name: root.element.name.to_string(),
                position,
                coarser: false,
                parts,
            });
        }
    }
    if !scene.anim_curves.is_empty() {
        note(&mut known.notes, NO_ANIMATIONS);
    }
    if pieces.is_empty() {
        return Err("it has no triangles".into());
    }
    if let Some(cache) = cache.filter(|_| known.has_written) {
        cache.tidy();
    }
    Ok(Model {
        pieces,
        images: known.images,
        notes: known.notes,
    })
}

/// The objects inside one that are shown.
fn children<'a>(node: &'a ufbx::Node, notes: &mut Notes) -> Vec<&'a ufbx::Node> {
    let all: Vec<&ufbx::Node> = node.children.iter().map(|child| &**child).collect();
    let names = || all.iter().map(|child| &*child.element.name);
    let simpler = coarser(names());
    // A group of levels of detail lists them from the finest on, whatever their names are.
    let unnamed = names().all(|name| level_of(name).is_none());
    let in_order = node.attrib_type == ufbx::ElementType::LodGroup && unnamed;
    let mut shown = Vec::new();
    for (index, (child, is_coarser)) in all.into_iter().zip(simpler).enumerate() {
        if is_coarser || in_order && index > 0 {
            note(notes, ONE_LEVEL);
        } else {
            shown.push(child);
        }
    }
    shown
}

fn matrix(m: &ufbx::Matrix) -> Mat4 {
    let column = |x: f64, y: f64, z: f64, w: f32| Vec4::new(x as f32, y as f32, z as f32, w);
    Mat4::from_cols(
        column(m.m00, m.m10, m.m20, 0.0),
        column(m.m01, m.m11, m.m21, 0.0),
        column(m.m02, m.m12, m.m22, 0.0),
        column(m.m03, m.m13, m.m23, 1.0),
    )
}

fn vector(v: ufbx::Vec3) -> Vec3 {
    Vec3::new(v.x as f32, v.y as f32, v.z as f32)
}

/// The number that a property of a material has, if the file says one.
fn number(map: &ufbx::MaterialMap, otherwise: f32) -> f32 {
    if map.has_value {
        map.value_vec4.x as f32
    } else {
        otherwise
    }
}

fn color(map: &ufbx::MaterialMap, otherwise: Vec3) -> Vec3 {
    let value = &map.value_vec4;
    if map.has_value {
        Vec3::new(value.x as f32, value.y as f32, value.z as f32)
    } else {
        otherwise
    }
}

fn texture(map: &ufbx::MaterialMap) -> Option<&ufbx::Texture> {
    let texture = map.texture.as_deref().filter(|_| map.texture_enabled)?;
    // Of several layers, the first.
    Some(
        texture
            .file_textures
            .first()
            .map_or(texture, |first| &**first),
    )
}

/// A material as it is shown, and where on its images each place of the mesh goes.
#[derive(Clone, Copy)]
struct Surface {
    material: Material,
    two_sided: bool,
    moved: Option<Mat4>,
}

/// The images that are used, each once, and the materials.
struct Known<'a> {
    folder: &'a Path,
    images: Vec<Arc<Image>>,
    /// By the textures that an image is made of, and what it is made for.
    places: HashMap<(Option<u32>, Option<u32>, u8), Option<usize>>,
    materials: HashMap<u32, Surface>,
    cache: Option<&'a TextureCache>,
    /// The cache has new files.
    has_written: bool,
    notes: Notes,
}

impl Known<'_> {
    /// Adds the triangles of a mesh, one part for each of its materials.
    fn parts(
        &mut self,
        node: &ufbx::Node,
        mesh: &ufbx::Mesh,
        place: Mat4,
        parts: &mut Vec<(Mesh, Material)>,
    ) -> Result<(), String> {
        let turn = Mat3::from_mat4(place);
        let normals = turn.inverse().transpose();
        let mirrored = turn.determinant() < 0.0;
        let mut corners = vec![0; mesh.max_face_triangles * 3];
        for part in mesh.material_parts.iter() {
            if part.num_triangles == 0 {
                if part.num_point_faces + part.num_line_faces > 0 {
                    note(&mut self.notes, "Its points and lines are left out.");
                }
                continue;
            }
            // The same mesh can have other materials where it is used again.
            let index = part.index as usize;
            let material = (node.materials.get(index)).or_else(|| mesh.materials.get(index));
            let surface = match material {
                Some(material) => self.material(material)?,
                None => Surface {
                    material: Material::plain([0.8; 3], 0.8),
                    two_sided: false,
                    moved: None,
                },
            };
            let has_uvs = mesh.vertex_uv.exists;
            let mut points = Vec::new();
            let mut uvs = Vec::new();
            let mut indices = Vec::new();
            // Corners that are alike become one point.
            let mut seen = HashMap::new();
            for &face in part.face_indices.iter() {
                let face = mesh.faces[face as usize];
                let count = ufbx::triangulate_face(&mut corners, mesh, face) as usize;
                for triangle in corners[..count * 3].as_chunks_mut::<3>().0 {
                    if mirrored {
                        triangle.swap(1, 2);
                    }
                    for &mut corner in triangle {
                        let corner = corner as usize;
                        let point = place.transform_point3(vector(mesh.vertex_position[corner]));
                        if !point.is_finite() {
                            return Err("a mesh has a number that is too large".into());
                        }
                        let normal = normals * vector(mesh.vertex_normal[corner]);
                        let normal = normal.normalize_or(Vec3::Y);
                        let uv = has_uvs.then(|| {
                            let uv = mesh.vertex_uv[corner];
                            let mut uv = Vec3::new(uv.x as f32, uv.y as f32, 0.0);
                            if let Some(moved) = surface.moved {
                                uv = moved.transform_point3(uv);
                            }
                            // v points up in the file.
                            [uv.x, 1.0 - uv.y]
                        });
                        let key = (
                            point.to_array().map(f32::to_bits),
                            normal.to_array().map(f32::to_bits),
                            uv.map(|uv| uv.map(f32::to_bits)),
                        );
                        let index = *seen.entry(key).or_insert_with(|| {
                            points.push((point, normal));
                            uvs.extend(uv);
                            points.len() as u32 - 1
                        });
                        indices.push(index);
                    }
                }
            }
            if indices.is_empty() {
                continue;
            }
            let mut mesh = Mesh::new(points, indices, has_uvs.then_some(uvs));
            mesh.two_sided = surface.two_sided;
            mesh.cutout = surface.material.images.cutoff > 0.0;
            parts.push((mesh, surface.material));
        }
        Ok(())
    }

    fn material(&mut self, material: &ufbx::Material) -> Result<Surface, String> {
        let id = material.element.element_id;
        if let Some(&surface) = self.materials.get(&id) {
            return Ok(surface);
        }
        let pbr = &material.pbr;
        let colors = texture(&pbr.base_color);
        let opacity = texture(&pbr.opacity);
        let cutoff = if opacity.is_some() { 0.5 } else { 0.0 };
        let color_image = self.color_image(colors, opacity, cutoff);
        let normal = texture(&pbr.normal_map);
        let normal = normal.and_then(|normal| {
            let key = (Some(normal.element.element_id), None, 1);
            self.image(key, false, 0.0, |known| known.open(normal, false))
        });
        let rough = texture(&pbr.roughness);
        let metal = texture(&pbr.metalness);
        let mixed = self.mixed_image(rough, metal);
        // Where an image says it, the number doesn't count. Without the image, the number does.
        let value = |used: Option<&ufbx::Texture>, map, otherwise: f32| match used {
            Some(_) if mixed.is_some() => 1.0,
            _ => number(map, otherwise).clamp(0.0, 1.0),
        };
        // With an image, the color of the file is replaced by it, and only its strength counts.
        let mut tint = color(&pbr.base_color, Vec3::splat(0.8));
        if colors.is_some() && color_image.is_some() {
            tint = Vec3::ONE;
        }
        let glow = color(&pbr.emission_color, Vec3::ZERO) * number(&pbr.emission_factor, 0.0);
        if glow.max_element() > 0.0 {
            note(&mut self.notes, "Its glow is left out.");
        }
        if opacity.is_none() && number(&pbr.opacity, 1.0) < 1.0 {
            note(&mut self.notes, SEE_THROUGH);
        }
        let surface = Surface {
            material: Material {
                color: tint * number(&pbr.base_factor, 1.0).clamp(0.0, 1.0),
                roughness: value(rough, &pbr.roughness, 0.8),
                metallic: value(metal, &pbr.metalness, 0.0),
                images: Images {
                    color: color_image,
                    normal,
                    surface: mixed,
                    cutoff: if color_image.is_some() { cutoff } else { 0.0 },
                },
                ..Material::plain([0.0; 3], 0.0)
            },
            two_sided: material.features.double_sided.enabled,
            moved: colors
                .filter(|texture| texture.has_uv_transform)
                .map(|texture| matrix(&texture.uv_to_texture)),
        };
        self.materials.insert(id, surface);
        Ok(surface)
    }

    /// The color, with holes where the opacity image is dark.
    fn color_image(
        &mut self,
        colors: Option<&ufbx::Texture>,
        opacity: Option<&ufbx::Texture>,
        cutoff: f32,
    ) -> Option<usize> {
        let id = |texture: &ufbx::Texture| texture.element.element_id;
        let key = (colors.map(id), opacity.map(id), 0);
        self.image(key, true, cutoff, |known| {
            let mut image = colors.and_then(|colors| known.open(colors, true));
            if let Some(mask) = opacity.and_then(|opacity| known.open(opacity, false)) {
                let size = image.as_ref().unwrap_or(&mask).dimensions();
                let mask = resized(mask, size);
                // An image with holes of its own says it in its alpha, a mask in its brightness.
                let by_alpha = mask.pixels().any(|pixel| pixel[3] < 255);
                let image = image
                    .get_or_insert_with(|| RgbaImage::from_pixel(size.0, size.1, [255; 4].into()));
                for (pixel, mask) in image.pixels_mut().zip(mask.pixels()) {
                    pixel[3] = mask[if by_alpha { 3 } else { 0 }];
                }
            }
            image
        })
    }

    /// One image with the roughness in green and the metal in blue, as materials read them.
    fn mixed_image(
        &mut self,
        rough: Option<&ufbx::Texture>,
        metal: Option<&ufbx::Texture>,
    ) -> Option<usize> {
        let id = |texture: &ufbx::Texture| texture.element.element_id;
        let key = (rough.map(id), metal.map(id), 2);
        self.image(key, false, 0.0, |known| {
            let rough = rough.and_then(|rough| known.open(rough, false));
            let metal = metal.and_then(|metal| known.open(metal, false));
            let size = rough.as_ref().or(metal.as_ref())?.dimensions();
            let mut mixed = RgbaImage::from_pixel(size.0, size.1, [255; 4].into());
            for (channel, image) in [(1, rough), (2, metal)] {
                if let Some(image) = image {
                    let image = resized(image, size);
                    for (pixel, value) in mixed.pixels_mut().zip(image.pixels()) {
                        pixel[channel] = value[0];
                    }
                }
            }
            Some(mixed)
        })
    }

    /// Where the image is that `make` makes, which is only asked once.
    fn image(
        &mut self,
        key: (Option<u32>, Option<u32>, u8),
        is_color: bool,
        cutoff: f32,
        make: impl FnOnce(&mut Self) -> Option<RgbaImage>,
    ) -> Option<usize> {
        if key.0.is_none() && key.1.is_none() {
            return None;
        }
        if let Some(&place) = self.places.get(&key) {
            return place;
        }
        let place = make(self).map(|image| {
            let (image, is_new) = Image::cached(image, is_color, cutoff, self.cache);
            self.has_written |= is_new;
            self.images.push(Arc::new(image));
            self.images.len() - 1
        });
        self.places.insert(key, place);
        place
    }

    /// Reads the pixels of a texture: from inside the file, or from a file near it.
    fn open(&mut self, texture: &ufbx::Texture, is_color: bool) -> Option<RgbaImage> {
        let image = if texture.content.is_empty() {
            // Paths often are those of the computer that the file was made on.
            let relative = texture.relative_filename.replace('\\', "/");
            let name = relative.rsplit('/').next().unwrap_or_default();
            let places = [
                Path::new(&*texture.filename).to_path_buf(),
                self.folder.join(&relative),
                self.folder.join(name),
                self.folder.join("textures").join(name),
            ];
            let found = places.iter().find(|place| place.is_file());
            found.and_then(|place| {
                let reader = image::ImageReader::open(place).ok()?;
                let image = reader.with_guessed_format().ok()?.decode().ok();
                image.or_else(|| gray_exr(place))
            })
        } else {
            let content = std::io::Cursor::new(&texture.content[..]);
            let reader = image::ImageReader::new(content).with_guessed_format().ok();
            reader.and_then(|reader| reader.decode().ok())
        };
        if image.is_none() {
            note(&mut self.notes, MISSING_IMAGE);
        }
        image.map(|image| match image {
            // Such as EXR files hold light, and colors are stored the way screens take them.
            DynamicImage::ImageRgb32F(_) | DynamicImage::ImageRgba32F(_) if is_color => {
                let mut image = image.into_rgba32f();
                for pixel in image.pixels_mut() {
                    for channel in &mut pixel.0[..3] {
                        *channel = channel.max(0.0).powf(1.0 / 2.2);
                    }
                }
                DynamicImage::ImageRgba32F(image).into_rgba8()
            }
            image => image.into_rgba8(),
        })
    }
}

/// An EXR file with a single channel, as roughness and metal often are. `image` only reads colors.
fn gray_exr(path: &Path) -> Option<DynamicImage> {
    use exr::prelude::{ReadChannels, ReadLayers, read};
    let file = read()
        .no_deep_data()
        .largest_resolution_level()
        .all_channels()
        .first_valid_layer()
        .all_attributes()
        .from_file(path)
        .ok()?;
    let layer = file.layer_data;
    let [channel] = &layer.channel_data.list[..] else {
        return None;
    };
    let (width, height) = (layer.size.width() as u32, layer.size.height() as u32);
    let values = channel.sample_data.values_as_f32();
    let pixels: Vec<f32> = values.flat_map(|value| [value; 3]).collect();
    image::Rgb32FImage::from_raw(width, height, pixels).map(DynamicImage::ImageRgb32F)
}

fn resized(image: RgbaImage, (width, height): (u32, u32)) -> RgbaImage {
    if image.dimensions() == (width, height) {
        image
    } else {
        imageops::resize(&image, width, height, imageops::FilterType::Triangle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A square of one face, 200 wide in a file that counts in centimeters with z up, with an
    /// image, and a second one as its simpler version.
    const SQUARE: &str = r#"; FBX 7.4.0 project file
FBXHeaderExtension:  {
    FBXVersion: 7400
}
GlobalSettings:  {
    Version: 1000
    Properties70:  {
        P: "UpAxis", "int", "Integer", "",2
        P: "UpAxisSign", "int", "Integer", "",1
        P: "FrontAxis", "int", "Integer", "",1
        P: "FrontAxisSign", "int", "Integer", "",-1
        P: "CoordAxis", "int", "Integer", "",0
        P: "CoordAxisSign", "int", "Integer", "",1
        P: "UnitScaleFactor", "double", "Number", "",1
    }
}
Objects:  {
    Geometry: 100, "Geometry::", "Mesh" {
        Vertices: *12 {
            a: -100,0,-100,100,0,-100,100,0,100,-100,0,100
        }
        PolygonVertexIndex: *4 {
            a: 0,1,2,-4
        }
        LayerElementUV: 0 {
            MappingInformationType: "ByPolygonVertex"
            ReferenceInformationType: "Direct"
            UV: *8 {
                a: 0,0,1,0,1,1,0,1
            }
        }
        Layer: 0 {
            LayerElement:  {
                Type: "LayerElementUV"
                TypedIndex: 0
            }
        }
    }
    Model: 200, "Model::Square_LOD0", "Mesh" {
        Version: 232
        Properties70:  {
            P: "Lcl Translation", "Lcl Translation", "", "A",0,0,300
        }
    }
    Model: 201, "Model::Square_LOD1", "Mesh" {
        Version: 232
    }
    Material: 300, "Material::red", "" {
        ShadingModel: "lambert"
        Properties70:  {
            P: "DiffuseColor", "Color", "", "A",1,0,0
        }
    }
    Texture: 400, "Texture::a", "" {
        RelativeFilename: "a.png"
    }
}
Connections:  {
    C: "OO",200,0
    C: "OO",201,0
    C: "OO",100,200
    C: "OO",100,201
    C: "OO",300,200
    C: "OO",300,201
    C: "OP",400,300, "DiffuseColor"
}
"#;

    #[test]
    #[ignore]
    fn dump() {
        for path in std::env::var("DUMP").unwrap().split(',') {
            let started = std::time::Instant::now();
            let model = Model::open(Path::new(path), None).unwrap();
            println!(
                "{path} {:?} images {} {:?}",
                started.elapsed(),
                model.images.len(),
                model.notes
            );
            for p in &model.pieces {
                for (m, mat) in &p.parts {
                    println!(
                        "  {} coarser={} at {} corners {:?} tris {} color {} r {} m {} {:?}",
                        p.name,
                        p.coarser,
                        p.position,
                        m.corners(),
                        m.indices.len() / 3,
                        mat.color,
                        mat.roughness,
                        mat.metallic,
                        (
                            mat.images.color,
                            mat.images.normal,
                            mat.images.surface,
                            mat.images.cutoff
                        )
                    );
                }
            }
        }
    }

    #[test]
    fn an_fbx_file_becomes_a_mesh_in_meters_without_its_simpler_versions() {
        let dir = std::env::temp_dir().join(format!("maximus-fbx-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("square.FBX");
        fs::write(&path, SQUARE).unwrap();
        // Without its image it still opens.
        let model = Model::open(&path, None).unwrap();
        assert!(model.images.is_empty());
        assert_eq!(model.notes, [MISSING_IMAGE, ONE_LEVEL]);
        assert_eq!(model.pieces[0].parts[0].1.color, Vec3::X);
        let pixel = RgbaImage::from_pixel(2, 2, [0, 0, 255, 255].into());
        pixel.save(dir.join("a.png")).unwrap();
        let model = Model::open(&path, None).unwrap();
        let [piece] = &model.pieces[..] else {
            panic!("one piece");
        };
        assert_eq!(piece.name, "Square_LOD0");
        assert!(piece.position.abs_diff_eq(Vec3::Y * 3.0, 1e-5));
        let (mesh, material) = &piece.parts[0];
        assert_eq!((mesh.vertices.len(), mesh.indices.len()), (4, 6));
        let [low, high] = mesh.corners();
        assert!(low.abs_diff_eq(Vec3::new(-1.0, -1.0, 0.0), 1e-5), "{low}");
        assert!(high.abs_diff_eq(Vec3::new(1.0, 1.0, 0.0), 1e-5), "{high}");
        // It faces the front, as the triangles go around.
        assert!(Vec3::from(mesh.vertices[0].normal).abs_diff_eq(Vec3::Z, 1e-5));
        assert_eq!(mesh.uvs.len(), 4);
        assert_eq!(material.images.color, Some(0));
        assert_eq!(material.color, Vec3::ONE);
        fs::write(&path, "not a model").unwrap();
        assert!(Model::open(&path, None).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
