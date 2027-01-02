//! Reading FBX files, with their images. The reading itself is done by ufbx.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use glam::{Mat3, Mat4, Quat, Vec3, Vec4};
use image::{DynamicImage, RgbaImage, imageops};

use super::{
    Image, Model, NO_GLOW, NO_TRIANGLES, ONE_LEVEL, Piece, SEE_THROUGH,
    bones::{self, Skeletons},
    coarser, level_of, note,
};
use crate::{
    faces::{Face, Shape},
    mesh::Mesh,
    packed,
    read_files::Stamp,
    scene::{Images, Material},
    skeleton::{Animation, BoneTrack, Keys, Place, Rig, SkinVertex, upright},
    texture_cache::TextureCache,
};

/// Objects inside objects, more than any real file has.
const DEEPEST: u32 = 512;

const HIDDEN: &str = "Its hidden objects are left out.";
const MISSING_IMAGE: &str = "Some of its images weren't found or couldn't be read.";

type Notes = Vec<&'static str>;

pub fn read(path: &Path, cache: Option<&TextureCache>) -> Result<Model, String> {
    // Whatever units and axes the file uses, the scene is in meters with y up.
    let options = ufbx::LoadOpts {
        target_axes: ufbx::CoordinateAxes::right_handed_y_up(),
        target_unit_meters: 1.0,
        generate_missing_normals: true,
        // Blender writes roughness and metal in places that are meant for something else.
        use_blender_pbr_material: true,
        // Some programs don't let the size of a bone count for those that hang on it.
        inherit_mode_handling: ufbx::InheritModeHandling::Compensate,
        node_depth_limit: DEEPEST,
        file_format: ufbx::FileFormat::Fbx,
        ..Default::default()
    };
    let data = packed::read(path).map_err(|error| error.to_string())?;
    let scene = ufbx::load_memory(&data, options).map_err(|error| error.description.to_string())?;
    let mut known = Known {
        folder: path.parent().unwrap_or(Path::new("")),
        images: Vec::new(),
        places: HashMap::new(),
        materials: HashMap::new(),
        unread: HashSet::new(),
        cache,
        has_written: false,
        notes: Vec::new(),
        files: Vec::new(),
    };
    let mut pieces = Vec::new();
    let roots = visible(&scene.root_node, &mut known.notes);
    let simpler = coarser(roots.iter().map(|node| &*node.element.name));
    let names = scene.nodes.iter().map(|node| node.element.name.to_string());
    let names = bones::unlike(names);
    let skeletons = skeletons(&scene, &names, &roots, &simpler);
    let bone_names = Bones { names: &names };
    for planned in skeletons.plan(roots.len()) {
        let (index, root) = (planned.root, &roots[planned.root]);
        // No scene has used them yet, so they don't have to be kept at all.
        if simpler[index] {
            note(&mut known.notes, ONE_LEVEL);
            continue;
        }
        let position = matrix(&root.node_to_world).w_axis.truncate();
        let mut piece = Piece {
            name: root.element.name.to_string(),
            position,
            coarser: planned.is_part,
            parts: Vec::new(),
            rig: None,
        };
        let (members, mut rig) = match planned.group {
            Some((members, bones)) => {
                let top = place(&scene.root_node.local_transform).matrix();
                let rig = Rig {
                    bones,
                    joints: Vec::new(),
                    base: Mat4::from_translation(-position) * top,
                    bends: false,
                    face: Face::default(),
                };
                (members, Some(rig))
            }
            None => (vec![index], None),
        };
        for member in members {
            let mut waiting = vec![roots[member]];
            while let Some(node) = waiting.pop() {
                waiting.extend(children(node, &mut known.notes));
                if let Some(mesh) = &node.mesh {
                    let (place, follows) = match &mut rig {
                        Some(rig) => (Mat4::IDENTITY, Some(bone_names.follows(node, mesh, rig)?)),
                        None => {
                            let place = matrix(&node.geometry_to_world);
                            (Mat4::from_translation(-position) * place, None)
                        }
                    };
                    known.parts(node, mesh, place, follows.as_ref(), &mut piece.parts)?;
                }
            }
        }
        if let Some(rig) = rig {
            piece.hang_on(rig);
        }
        for (mesh, material) in &mut piece.parts {
            mesh.tile_without_uvs(material.images.any());
        }
        if !piece.parts.is_empty() {
            pieces.push(piece);
        }
    }
    let animations = bones::named(animations(&scene, &names), path);
    if pieces.is_empty() && animations.is_empty() {
        return Err(NO_TRIANGLES.into());
    }
    if let Some(cache) = cache.filter(|_| known.has_written) {
        cache.tidy();
    }
    Ok(Model {
        pieces,
        animations,
        images: known.images,
        notes: known.notes,
        files: known.files,
    })
}

fn place(transform: &ufbx::Transform) -> Place {
    let rotation = quat(transform.rotation);
    Place {
        position: vector(transform.translation),
        rotation: upright(rotation),
        scale: vector(transform.scale),
    }
}

fn quat(q: ufbx::Quat) -> Quat {
    Quat::from_xyzw(q.x as f32, q.y as f32, q.z as f32, q.w as f32)
}

fn id(node: &ufbx::Node) -> usize {
    node.element.typed_id as usize
}

fn skeletons(
    scene: &ufbx::Scene,
    names: &[String],
    roots: &[&ufbx::Node],
    simpler: &[bool],
) -> Skeletons {
    let mut skeletons = Skeletons::new(scene.nodes.len());
    let top = scene.root_node.children.iter();
    let mut waiting: Vec<(&ufbx::Node, _)> = top.map(|node| (&**node, None)).collect();
    while let Some((node, parent)) = waiting.pop() {
        let index = id(node);
        skeletons.add(index, parent, &names[index], place(&node.local_transform));
        waiting.extend(node.children.iter().map(|child| (&**child, Some(index))));
    }
    for node in scene.nodes.iter() {
        let Some(mesh) = &node.mesh else {
            continue;
        };
        skeletons.has_mesh(id(node));
        if !mesh.blend_deformers.is_empty() {
            skeletons.moves(id(node));
        }
        let clusters = mesh.skin_deformers.iter().flat_map(|skin| &skin.clusters);
        for bone in clusters.filter_map(|cluster| cluster.bone_node.as_ref()) {
            skeletons.join(id(node), id(bone));
        }
    }
    let values = scene.anim_layers.iter().flat_map(|layer| &layer.anim_props);
    for moved in values {
        if moved.element.type_ == ufbx::ElementType::Node && moved.prop_name.starts_with("Lcl ") {
            skeletons.moves(moved.element.typed_id as usize);
        }
    }
    let roots: Vec<_> = roots.iter().map(|root| id(root)).collect();
    skeletons.finish(&roots, simpler);
    skeletons
}

/// The animations, with a value for every moment where the curves of the file bend.
fn animations(scene: &ufbx::Scene, names: &[String]) -> Vec<Animation> {
    let stacks = scene.anim_stacks.iter();
    let animations = stacks.filter_map(|stack| {
        let options = ufbx::BakeOpts {
            trim_start_time: true,
            key_reduction_enabled: true,
            key_reduction_rotation: true,
            ..Default::default()
        };
        let baked = ufbx::bake_anim(scene, &stack.anim, options).ok()?;
        let vectors = |keys: &[ufbx::BakedVec3]| {
            let times = keys.iter().map(|key| key.time as f32).collect();
            Keys::new(
                times,
                keys.iter().map(|key| vector(key.value)).collect(),
                false,
            )
        };
        let tracks = baked.nodes.iter().filter_map(|node| {
            let index = node.typed_id as usize;
            // The top of the file turns and scales everything into meters, and doesn't move.
            let own = scene.nodes.get(index).filter(|node| !node.is_root)?;
            let turns = node.rotation_keys.iter();
            let (times, values) = turns
                .map(|key| {
                    let rotation = upright(quat(key.value));
                    (key.time as f32, rotation)
                })
                .unzip();
            let above = std::iter::successors(own.parent.as_deref(), |node| node.parent.as_deref());
            let hangs = above.fold(Quat::IDENTITY, |below, node| {
                place(&node.local_transform).rotation * below
            });
            Some(BoneTrack {
                bone: names[index].clone(),
                rest: place(&own.local_transform),
                hangs: hangs.normalize(),
                positions: vectors(&node.translation_keys).unwrap_or_default(),
                rotations: Keys::new(times, values, false).unwrap_or_default(),
                scales: vectors(&node.scale_keys).unwrap_or_default(),
            })
        });
        // A channel has the strength of a shape, from 0 to 100.
        let mut shapes: Vec<(String, Keys<f32>)> = Vec::new();
        for element in baked.elements.iter() {
            let mut channels = scene.blend_channels.iter();
            let channel = channels.find(|one| one.element.element_id == element.element_id);
            let Some(channel) = channel else { continue };
            let name = shape_name(channel);
            let keys = (element.props.iter()).find(|prop| &*prop.name == "DeformPercent");
            let keys = keys.and_then(|prop| {
                let times = prop.keys.iter().map(|key| key.time as f32).collect();
                let values = prop.keys.iter().map(|key| key.value.x as f32 / 100.0);
                Keys::new(times, values.collect(), false)
            });
            if let Some(keys) = keys
                && !shapes.iter().any(|(known, _)| *known == name)
            {
                shapes.push((name, keys));
            }
        }
        Animation::new(stack.element.name.to_string(), tracks.collect(), shapes)
    });
    animations.collect()
}

/// What a shape is called. Maya puts the name of what has it in front.
fn shape_name(channel: &ufbx::BlendChannel) -> String {
    let name = &*channel.element.name;
    name.rsplit('.').next().unwrap_or(name).to_owned()
}

/// For each point of a mesh, the joints that it follows and how much.
type Following = Vec<Vec<(u16, f32)>>;

struct Bones<'a> {
    names: &'a [String],
}

impl Bones<'_> {
    fn find(&self, rig: &Rig, node: &ufbx::Node) -> Option<usize> {
        let name = &self.names[id(node)];
        rig.bones.iter().position(|bone| bone.name == *name)
    }

    /// What the mesh of an object follows, which gets a place in the rig.
    fn follows(
        &self,
        node: &ufbx::Node,
        mesh: &ufbx::Mesh,
        rig: &mut Rig,
    ) -> Result<Following, String> {
        let own = self.find(rig, node).ok_or("an object has no place")?;
        // For what follows no bone, or if there are none.
        let whole = bones::joint(rig, own, matrix(&node.geometry_to_node))?;
        let mut following = vec![Vec::new(); mesh.num_vertices];
        if let Some(skin) = mesh.skin_deformers.first() {
            let mut joints = Vec::new();
            for cluster in &skin.clusters {
                let bone = cluster.bone_node.as_ref();
                let bone = bone.and_then(|bone| self.find(rig, bone));
                joints.push(match bone {
                    Some(bone) => {
                        rig.bends = true;
                        let inverse = matrix(&cluster.geometry_to_bone);
                        Some(bones::joint(rig, bone, inverse)?)
                    }
                    None => None,
                });
            }
            for (follows, vertex) in following.iter_mut().zip(skin.vertices.iter()) {
                let first = vertex.weight_begin as usize;
                let weights = skin.weights.get(first..first + vertex.num_weights as usize);
                for weight in weights.into_iter().flatten() {
                    let joint = joints.get(weight.cluster_index as usize).copied();
                    if let Some(joint) = joint.flatten().filter(|_| weight.weight > 0.0) {
                        follows.push((joint, weight.weight as f32));
                    }
                }
            }
        }
        for follows in &mut following {
            if follows.is_empty() {
                follows.push((whole, 1.0));
            }
        }
        Ok(following)
    }
}

/// The shapes of a mesh: how strong each is at rest, and how far it moves its points.
fn shapes_of(mesh: &ufbx::Mesh) -> Vec<(String, f32, HashMap<u32, Vec3>)> {
    let channels = mesh
        .blend_deformers
        .iter()
        .flat_map(|deformer| &deformer.channels);
    let shapes = channels.filter_map(|channel| {
        let shape = channel.target_shape.as_ref()?;
        let vertices = shape.offset_vertices.iter().copied();
        let ways = shape.position_offsets.iter().map(|way| vector(*way));
        let usual = channel.weight as f32;
        let usual = if usual.is_finite() { usual } else { 0.0 };
        Some((shape_name(channel), usual, vertices.zip(ways).collect()))
    });
    shapes.collect()
}

/// The objects inside one that aren't hidden.
fn visible<'a>(node: &'a ufbx::Node, notes: &mut Notes) -> Vec<&'a ufbx::Node> {
    let all = node.children.iter().map(|child| &**child);
    let (shown, hidden): (Vec<_>, Vec<_>) = all.partition(|child: &&ufbx::Node| child.visible);
    if !hidden.is_empty() {
        note(notes, HIDDEN);
    }
    shown
}

/// The objects inside one that are shown.
fn children<'a>(node: &'a ufbx::Node, notes: &mut Notes) -> Vec<&'a ufbx::Node> {
    let all = visible(node, notes);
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

/// The images that something is made of, and what it is made for.
type ImageKey = (Option<String>, Option<String>, u8);

/// What says which image a texture has, so that textures of one file share it.
fn source(texture: &ufbx::Texture) -> String {
    let names = [&texture.relative_filename, &texture.absolute_filename];
    match names.iter().find(|name| !name.is_empty()) {
        Some(name) => name.to_string(),
        None => format!("#{}", texture.element.element_id),
    }
}

/// The images that are used, each once, and the materials.
struct Known<'a> {
    folder: &'a Path,
    images: Vec<Arc<Image>>,
    /// By the files that an image is made of, and what it is made for.
    places: HashMap<ImageKey, Option<usize>>,
    materials: HashMap<u32, Surface>,
    /// The images that textures name and that couldn't be read.
    unread: HashSet<String>,
    cache: Option<&'a TextureCache>,
    /// The cache has new files.
    has_written: bool,
    notes: Notes,
    /// The images beside it, or where a missing one could be.
    files: Vec<Stamp>,
}

impl Known<'_> {
    /// Adds the triangles of a mesh, one part for each of its materials.
    fn parts(
        &mut self,
        node: &ufbx::Node,
        mesh: &ufbx::Mesh,
        place: Mat4,
        follows: Option<&Following>,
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
            let mut skin = Vec::new();
            let mut sources = Vec::new();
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
                        // Two points at the same place can follow different bones.
                        let source = follows.map(|_| mesh.vertex_indices[corner]);
                        let key = (
                            source,
                            point.to_array().map(f32::to_bits),
                            normal.to_array().map(f32::to_bits),
                            uv.map(|uv| uv.map(f32::to_bits)),
                        );
                        let index = *seen.entry(key).or_insert_with(|| {
                            points.push((point, normal));
                            if let Some((follows, source)) = follows.zip(source) {
                                let follows = follows[source as usize].iter().copied();
                                skin.push(SkinVertex::new(point, normal, follows));
                                sources.push(source);
                            }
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
            // A part of a character that is also read without its bones stays as it is.
            let shapes = match skin.is_empty() {
                true => Vec::new(),
                false => shapes_of(mesh),
            };
            let mut mesh = Mesh::new(points, indices, has_uvs.then_some(uvs));
            mesh.skin = skin;
            let turn = Mat3::from_mat4(place);
            for (name, usual, ways) in &shapes {
                let way = |vertex: usize| {
                    let way = ways.get(&sources[vertex]).copied().unwrap_or_default();
                    turn * way
                };
                // The file knows directions only for each point, not for each side of an edge.
                let mut shape = Shape::new(name, &mesh, way, None);
                shape.usual = *usual;
                if !shape.moves.is_empty() {
                    mesh.shapes.push(shape);
                }
            }
            mesh.two_sided = surface.two_sided;
            mesh.name = material.map_or(String::new(), |known| known.element.name.to_string());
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
        let mut opacity = texture(&pbr.opacity);
        if opacity.is_none() {
            // Lambert and Phong materials say it as how see-through they are. Whether dark or
            // bright is see-through differs between programs, but the alpha of an image doesn't.
            let old = &material.fbx;
            let named = texture(&old.transparency_color);
            let named = named.or_else(|| texture(&old.transparency_factor));
            if let Some(named) = named {
                let image = self.open(named, false);
                if image.is_some_and(|image| image.pixels().any(|pixel| pixel[3] < 255)) {
                    opacity = Some(named);
                } else {
                    note(&mut self.notes, SEE_THROUGH);
                }
            }
        }
        let cutoff = if opacity.is_some() { 0.5 } else { 0.0 };
        let color_image = self.color_image(colors, opacity, cutoff);
        let normal = texture(&pbr.normal_map);
        let normal = normal.and_then(|normal| {
            let key = (Some(source(normal)), None, 1);
            self.image(key, false, 0.0, |known| known.open(normal, false))
        });
        let rough = texture(&pbr.roughness);
        let metal = texture(&pbr.metalness);
        let mixed = self.mixed_image(rough, metal);
        // Where an image says it, the number doesn't count. Without the image, the number does.
        let read = |used: &ufbx::Texture| !self.unread.contains(&source(used));
        let value = |used: Option<&ufbx::Texture>, map, otherwise: f32| match used {
            Some(used) if mixed.is_some() && read(used) => 1.0,
            _ => number(map, otherwise).clamp(0.0, 1.0),
        };
        // With an image, the color of the file is replaced by it, and only its strength counts.
        let mut tint = color(&pbr.base_color, Vec3::splat(0.8));
        if colors.is_some_and(read) && color_image.is_some() {
            tint = Vec3::ONE;
        }
        let roughness = value(rough, &pbr.roughness, 0.8);
        let metallic = value(metal, &pbr.metalness, 0.0);
        let glow = color(&pbr.emission_color, Vec3::ZERO) * number(&pbr.emission_factor, 0.0);
        if glow.max_element() > 0.0 {
            note(&mut self.notes, NO_GLOW);
        }
        if opacity.is_none() && number(&pbr.opacity, 1.0) < 1.0 {
            note(&mut self.notes, SEE_THROUGH);
        }
        let surface = Surface {
            material: Material {
                color: tint * number(&pbr.base_factor, 1.0).clamp(0.0, 1.0),
                roughness,
                metallic,
                images: Images {
                    color: color_image,
                    normal,
                    surface: mixed,
                    cutoff: if color_image.is_some() { cutoff } else { 0.0 },
                },
                ..Material::plain([0.0; 3], 0.0)
            },
            // Few files say it, and leaves would vanish from behind.
            two_sided: material.features.double_sided.enabled
                || cutoff > 0.0 && color_image.is_some(),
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
        let key = (colors.map(source), opacity.map(source), 0);
        // In the color image itself, only its alpha says where the holes are.
        let own = colors.map(source) == opacity.map(source);
        self.image(key, true, cutoff, |known| {
            let mut image = colors.and_then(|colors| known.open(colors, true));
            let mask = opacity.filter(|_| !own || colors.is_none());
            if let Some(mask) = mask.and_then(|mask| known.open(mask, false)) {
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
        let key = (rough.map(source), metal.map(source), 2);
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
        key: ImageKey,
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
            let absolute = texture.absolute_filename.replace('\\', "/");
            let named = if relative.is_empty() {
                &absolute
            } else {
                &relative
            };
            let name = named.rsplit('/').next().unwrap_or_default();
            let places = [
                self.folder.join(&relative),
                self.folder.join(name),
                self.folder.join("textures").join(name),
                PathBuf::from(&*texture.absolute_filename),
            ];
            let found = places.iter().position(|place| packed::is_file(place));
            // One that appears before it would be taken instead.
            let looked = found.map_or(places.len(), |found| found + 1);
            // Without a name, a place is only the folder.
            let looked = places[..looked].iter().filter(|place| !place.is_dir());
            self.files.extend(looked.map(Stamp::of));
            let found = found.map(|found| &places[found]);
            found.and_then(|place| {
                let reader = packed::image(place).ok()?;
                let image = reader.with_guessed_format().ok()?.decode().ok();
                image.or_else(|| gray_exr(place))
            })
        } else {
            let content = std::io::Cursor::new(&texture.content[..]);
            let mut reader = image::ImageReader::new(content);
            // A TGA file can't be told from its bytes.
            if texture
                .relative_filename
                .to_ascii_lowercase()
                .ends_with(".tga")
            {
                reader.set_format(image::ImageFormat::Tga);
            }
            let reader = match reader.format() {
                Some(_) => Some(reader),
                None => reader.with_guessed_format().ok(),
            };
            reader.and_then(|reader| reader.decode().ok())
        };
        if image.is_none() {
            self.unread.insert(source(texture));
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
    let source = std::io::BufReader::new(packed::open(path).ok()?);
    let file = read()
        .no_deep_data()
        .largest_resolution_level()
        .all_channels()
        .first_valid_layer()
        .all_attributes()
        .from_buffered(source)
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
pub mod tests {
    use super::*;
    use std::fs;

    /// A square of one face, 200 wide in a file that counts in centimeters with z up, with an
    /// image, and a second one as its simpler version.
    pub const SQUARE: &str = r#"; FBX 7.4.0 project file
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
        // A hidden object doesn't stand in the way of its simpler version.
        let hidden = SQUARE.replace(
            r#""A",0,0,300"#,
            "\"A\",0,0,300\n            P: \"Visibility\", \"Visibility\", \"\", \"A\",0",
        );
        fs::write(&path, hidden).unwrap();
        let model = Model::open(&path, None).unwrap();
        assert_eq!(model.pieces[0].name, "Square_LOD1");
        // Where one of two images is missing, the number of the file still counts.
        let shiny = SQUARE
            .replace(
                r#"1,0,0
        }"#,
                "1,0,0\n            P: \"ReflectionFactor\", \"Number\", \"\", \"A\",0\n        }",
            )
            .replace(
                "ShadingModel: \"lambert\"",
                "ShadingModel: \"phong\"",
            )
            .replace(
                r#"C: "OP",400,300, "DiffuseColor""#,
                "C: \"OP\",400,300, \"ShininessExponent\"\n    C: \"OP\",401,300, \"ReflectionFactor\"",
            )
            .replace(
                r#"    Texture: 400"#,
                "    Texture: 401, \"Texture::b\", \"\" {\n        RelativeFilename: \"gone.png\"\n    }\n    Texture: 400",
            )
            .replace(
                "FBXVersion: 7400",
                "FBXVersion: 7400\n    Creator: \"Blender (stable FBX IO) - 4.0.0 - 5.0.0\"",
            );
        fs::write(&path, shiny).unwrap();
        let model = Model::open(&path, None).unwrap();
        let material = model.pieces[0].parts[0].1;
        assert!(material.images.surface.is_some());
        assert_eq!((material.roughness, material.metallic), (1.0, 0.0));
        fs::write(&path, "not a model").unwrap();
        assert!(Model::open(&path, None).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
