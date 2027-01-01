//! Displacement: what a material's nodes say moves the surface itself, not only its light.
//!
//! The mesh is divided until it has enough points, and each point moves along the direction that the
//! surface faces. So shadows, reflections, path tracing and virtualized geometry see the real shape.
//! Physics, the mouse and the outline of what is selected still see the plain one.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::Arc,
    time::Instant,
};

use glam::{Mat4, Vec2, Vec3, vec2};

use crate::{
    material_graph::{Graph, Kind},
    material_values::{Heights, Points, evaluate},
    mesh::{Mesh, side_of},
    model::Image,
};

/// Which meshes, how they move, and where they are.
#[derive(Clone)]
pub struct Order<'a> {
    pub meshes: Vec<Arc<Mesh>>,
    /// The material, to know an older result of the same one.
    pub material: u32,
    pub graph: &'a Graph,
    pub transform: Mat4,
    /// Pictures of materials need fewer triangles, and no simpler versions.
    pub is_preview: bool,
}

struct Known {
    meshes: Vec<Arc<Mesh>>,
    material: u32,
    graph: Graph,
    /// Kept, so that no other image can be in the same place in memory.
    images: Vec<Arc<Image>>,
    scale: Vec3,
    /// None if it is the same everywhere.
    transform: Option<Mat4>,
    is_preview: bool,
    made: Vec<Arc<Mesh>>,
    used: u64,
}

/// What was displaced lately, so that it isn't done again whenever a scene changes.
#[derive(Default)]
pub struct Cache {
    known: RefCell<Vec<Known>>,
    /// The images with all their bits, by the ones that are drawn.
    heights: RefCell<Vec<Read>>,
    state: RefCell<State>,
}

/// An image, and all its bits if its file could be read.
type Read = (Arc<Image>, Option<Arc<Heights>>);

#[derive(Default)]
struct State {
    /// Counts the scenes, and the previews on their own: there are many more while a value is dragged.
    now: [u64; 2],
    /// Something is being dragged, so older results do for now.
    in_a_hurry: bool,
    is_behind: bool,
}

/// How many scenes something is kept for after it was last seen, for undo and for previews.
const KEPT: u64 = 24;
const PREVIEW_DETAIL: f32 = 30.0;

impl Cache {
    pub fn clear(&self) {
        self.known.borrow_mut().clear();
        self.heights.borrow_mut().clear();
    }

    /// Call before every scene, and before every preview.
    pub fn start(&self, is_preview: bool) {
        let mut state = self.state.borrow_mut();
        state.now[usize::from(is_preview)] += 1;
        let now = state.now;
        let mut known = self.known.borrow_mut();
        known.retain(|known| known.used + KEPT > now[usize::from(known.is_preview)]);
        let mut heights = self.heights.borrow_mut();
        heights.retain(|(image, _)| {
            let mut known = known.iter();
            known.any(|known| known.images.iter().any(|own| Arc::ptr_eq(own, image)))
        });
    }

    /// While something is dragged, a shape that is a little behind is better than waiting.
    /// Returns true if a scene has to be made again now that it is over.
    pub fn hurry(&self, in_a_hurry: bool) -> bool {
        let mut state = self.state.borrow_mut();
        state.in_a_hurry = in_a_hurry;
        !in_a_hurry && std::mem::take(&mut state.is_behind)
    }

    /// The displaced meshes. None if the material moves nothing. `image` finds an image by its id,
    /// and its file.
    pub fn displace(
        &self,
        order: &Order,
        image: &dyn Fn(u32) -> Option<(Arc<Image>, PathBuf)>,
    ) -> Option<Vec<Arc<Mesh>>> {
        let graph = order.graph.displacing()?;
        let scale = rounded(scale_of(order.transform));
        if scale.min_element() <= 0.0 || !scale.is_finite() {
            return None;
        }
        let transform = depends_on_place(&graph).then_some(order.transform);
        let mut images = BTreeMap::new();
        for id in graph.images() {
            if let Some(found) = image(id) {
                images.insert(id, found);
            }
        }
        let used: Vec<_> = images.values().map(|(image, _)| image.clone()).collect();
        let mut state = self.state.borrow_mut();
        let now = state.now[usize::from(order.is_preview)];
        let mut known = self.known.borrow_mut();
        let same = |a: &[Arc<Mesh>], b: &[Arc<Mesh>]| {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b))
        };
        let like = |known: &Known| {
            known.material == order.material
                && known.is_preview == order.is_preview
                && same(&known.meshes, &order.meshes)
        };
        let found = known.iter_mut().find(|known| {
            like(known)
                && known.scale == scale
                && known.transform == transform
                && known.graph.differs_only_in_layout(&graph)
                && known.images.len() == used.len()
                && known
                    .images
                    .iter()
                    .zip(&used)
                    .all(|(a, b)| Arc::ptr_eq(a, b))
        });
        if let Some(found) = found {
            found.used = now;
            return Some(found.made.clone());
        }
        if state.in_a_hurry
            && !order.is_preview
            && let Some(older) = known
                .iter_mut()
                .filter(|known| like(known))
                .max_by_key(|k| k.used)
        {
            state.is_behind = true;
            older.used = now;
            return Some(older.made.clone());
        }
        let start = Instant::now();
        let heights = |id: u32| {
            let (image, file) = images.get(&id)?;
            let mut heights = self.heights.borrow_mut();
            if let Some((_, known)) = heights.iter().find(|(known, _)| Arc::ptr_eq(known, image)) {
                return known.clone();
            }
            let found = Heights::open(file).map(Arc::new);
            heights.push((image.clone(), found.clone()));
            found
        };
        let moved = transform.unwrap_or(Mat4::from_scale(scale));
        let detail = match order.is_preview {
            true => graph.displacement.detail.min(PREVIEW_DETAIL),
            false => graph.displacement.detail,
        };
        let made = displaced(&order.meshes, &graph, moved, detail, &heights)?;
        let made: Vec<_> = made
            .into_iter()
            .map(|mesh| match order.is_preview {
                true => Arc::new(mesh),
                false => Arc::new(mesh.with_lods()),
            })
            .collect();
        let count: usize = made.iter().map(|mesh| mesh.indices.len() / 3).sum();
        log::debug!("displaced {count} triangles in {:?}", start.elapsed());
        known.push(Known {
            meshes: order.meshes.clone(),
            material: order.material,
            graph,
            images: used,
            scale,
            transform,
            is_preview: order.is_preview,
            made: made.clone(),
            used: now,
        });
        Some(made)
    }
}

fn scale_of(transform: Mat4) -> Vec3 {
    let axes = [transform.x_axis, transform.y_axis, transform.z_axis];
    Vec3::from(axes.map(|axis| axis.truncate().length()))
}

/// Without the small differences that come from turning something, so that it shares its shape with
/// copies that are turned differently.
fn rounded(scale: Vec3) -> Vec3 {
    scale.map(|part| {
        let step = 10f32.powf(part.log10().floor() - 3.0);
        (part / step).round() * step
    })
}

/// The size that something placed by Procedural Generation is displaced for. Each has a size of its
/// own, so those that are about as large share a shape, or there would be thousands.
pub fn shared_scale(transform: Mat4) -> Mat4 {
    let scale = scale_of(transform);
    let most = scale.max_element();
    let near = ((most.log2() * 2.0).round() / 2.0).exp2();
    Mat4::from_scale(scale * (near / most))
}

/// Whether the same mesh gets another shape somewhere else, or when it is turned.
fn depends_on_place(graph: &Graph) -> bool {
    graph.nodes.iter().any(|node| {
        let takes_place = node.kind.info().input("position").is_some();
        takes_place && graph.wire_to(node.id, "position").is_none()
            || node.kind == Kind::Fresnel && graph.wire_to(node.id, "normal").is_some()
            || matches!(
                node.kind,
                Kind::WorldPosition
                    | Kind::WorldAlignedTexture
                    | Kind::VertexNormal
                    | Kind::CameraVector
                    | Kind::Slope
                    | Kind::ReflectionVector
                    | Kind::VertexTangent
                    | Kind::CameraPosition
                    | Kind::CameraDirection
                    | Kind::ObjectPosition
                    | Kind::ObjectOrientation
                    | Kind::Transform
                    | Kind::TransformPosition
                    | Kind::WorldAlignedBlend
                    | Kind::RotateAboutAxis
                    | Kind::FuzzyShading
            )
    })
}

/// Meshes that touch, such as the parts of a terrain, still touch afterwards.
fn displaced(
    meshes: &[Arc<Mesh>],
    graph: &Graph,
    transform: Mat4,
    detail: f32,
    heights: &dyn Fn(u32) -> Option<Arc<Heights>>,
) -> Option<Vec<Mesh>> {
    let scale = scale_of(transform);
    let mut parts: Vec<_> = meshes.iter().map(|mesh| plain(mesh)).collect();
    divide(&mut parts, scale, detail * 1000.0);
    let normal_matrix = glam::Mat3::from_mat4(transform.inverse().transpose());

    let vertices = || parts.iter().flat_map(|part| &part.vertices);
    let normals =
        vertices().map(|vertex| (normal_matrix * Vec3::from(vertex.normal)).normalize_or(Vec3::Y));
    let normals: Vec<_> = normals.collect();
    let places = vertices().map(|vertex| transform.transform_point3(vertex.position.into()));
    let places: Vec<_> = places.collect();
    let mut uvs = Vec::with_capacity(places.len());
    let mut pairs = Vec::new();
    for part in &parts {
        let first = uvs.len() as u32;
        // Some of the triangles say how far apart points are.
        let triangles = part.indices.as_chunks::<3>().0;
        let step = (triangles.len() * parts.len() / 3000).max(1);
        let some = triangles.iter().step_by(step);
        pairs.extend(some.map(|[a, b, _]| [first + a, first + b]));
        for (index, vertex) in part.vertices.iter().enumerate() {
            let uv = part.uvs.get(index).copied().unwrap_or_default().into();
            uvs.push(match part.tiled {
                true => tiled_place(uv, vertex.position.into(), vertex.normal.into(), scale),
                false => uv,
            });
        }
    }
    let points = Points {
        uvs: &uvs,
        places: &places,
        normals: &normals,
        object: transform,
        pairs: &pairs,
    };
    let values = evaluate(graph, "displacement", &points, heights)?;

    // Where the surface has an edge or an image a seam, several points are in one place. They have
    // to move together, or there would be cracks.
    let mut groups: HashMap<[u32; 3], u32> = HashMap::with_capacity(values.len());
    let mut group_of = Vec::with_capacity(values.len());
    // The direction, the height and how many points there are.
    let mut sums: Vec<(Vec3, f32, f32)> = Vec::new();
    for (vertex, value) in vertices().zip(&values) {
        // Adding 0 makes -0 the same as 0.
        let place = vertex.position.map(|part| (part + 0.0).to_bits());
        let group = *groups.entry(place).or_insert_with(|| {
            sums.push((Vec3::ZERO, 0.0, 0.0));
            sums.len() as u32 - 1
        });
        let sum = &mut sums[group as usize];
        // As it is once the mesh has its size, but not turned yet.
        sum.0 += (Vec3::from(vertex.normal) / scale).normalize_or_zero();
        sum.1 += value;
        sum.2 += 1.0;
        group_of.push(group);
    }
    let settings = graph.displacement;
    let mut index = 0;
    for part in &mut parts {
        for vertex in &mut part.vertices {
            let (direction, sum, count) = sums[group_of[index] as usize];
            // Leaves have two sides, which would cancel each other out.
            let own = || (Vec3::from(vertex.normal) / scale).normalize_or_zero();
            let direction = match direction.length() > 0.01 * count {
                true => direction.normalize(),
                false => own(),
            };
            let far = (sum / count - settings.center) * settings.height;
            let moved = Vec3::from(vertex.position) + direction * far / scale;
            vertex.position = moved.to_array();
            index += 1;
        }
    }
    turn_normals(&mut parts, &group_of, sums.len());
    Some(parts)
}

/// A mesh without its simpler versions, that says where images go on it.
fn plain(mesh: &Mesh) -> Mesh {
    let mut plain = Mesh::new([], mesh.indices.clone(), None);
    plain.vertices = mesh.own_vertices().to_vec();
    plain.uvs.clone_from(&mesh.uvs);
    plain.uvs.truncate(plain.vertices.len());
    plain.two_sided = mesh.two_sided;
    plain.cutout = mesh.cutout;
    plain.tiled = mesh.tiled;
    plain.keeps_edge = mesh.keeps_edge;
    if plain.tiled {
        // Once it has bumps, the side can't be told from the direction any more.
        plain.tile_without_uvs(true);
    }
    plain
}

/// `image_place` in common.wgsl.
fn tiled_place(uv: Vec2, place: Vec3, normal: Vec3, scale: Vec3) -> Vec2 {
    let p = (place + 0.5) * scale;
    let side = if uv.x > 0.5 {
        (uv.x + 0.5) as u32
    } else {
        side_of(normal)
    } - 1;
    let way = if side % 2 == 1 { -1.0 } else { 1.0 };
    match side / 2 {
        0 => vec2(-p.z * way, -p.y),
        1 => vec2(p.x, p.z),
        _ => vec2(p.x * way, -p.y),
    }
}

/// Divides triangles until there are about `wanted` of them, all about as large.
///
/// Only the length of an edge says whether it is divided, so triangles on both sides of it agree.
fn divide(parts: &mut [Mesh], scale: Vec3, wanted: f32) {
    let corner =
        |part: &Mesh, index: u32| Vec3::from(part.vertices[index as usize].position) * scale;
    let mut area = 0.0;
    for part in parts.iter() {
        for &[a, b, c] in part.indices.as_chunks::<3>().0 {
            let [a, b, c] = [a, b, c].map(|index| corner(part, index));
            area += (b - a).cross(c - a).length() / 2.0;
        }
    }
    if !area.is_finite() || area <= 0.0 {
        return;
    }
    // Edges end up between half of this and all of it, so a triangle has about 0.2 times its square.
    let longest = area / wanted / 0.2;
    let count = |parts: &[Mesh]| {
        parts
            .iter()
            .map(|part| part.indices.len() / 3)
            .sum::<usize>()
    };
    // Each time, long edges get half as long.
    for _ in 0..24 {
        let mut is_done = true;
        for part in parts.iter_mut() {
            is_done &= !divide_once(part, scale, longest);
        }
        if is_done || count(parts) as f32 > wanted * 1.5 {
            break;
        }
    }
}

/// `longest` is squared. Returns false if every edge is short enough.
fn divide_once(part: &mut Mesh, scale: Vec3, longest: f32) -> bool {
    let mut middles: HashMap<[u32; 2], u32> = HashMap::new();
    let old = std::mem::take(&mut part.indices);
    let mut indices = Vec::with_capacity(old.len() * 2);
    for &triangle in old.as_chunks::<3>().0 {
        let mut middle = |a: u32, b: u32| {
            let [from, to] = [a, b].map(|index| part.vertices[index as usize]);
            let [start, end] = [from, to].map(|vertex| Vec3::from(vertex.position));
            if ((start - end) * scale).length_squared() <= longest {
                return None;
            }
            Some(*middles.entry([a.min(b), a.max(b)]).or_insert_with(|| {
                let normal = Vec3::from(from.normal) + Vec3::from(to.normal);
                part.vertices.push(crate::mesh::Vertex {
                    position: ((start + end) / 2.0).to_array(),
                    normal: normal.normalize_or(from.normal.into()).to_array(),
                });
                if !part.uvs.is_empty() {
                    let [from, to] = [a, b].map(|index| Vec2::from(part.uvs[index as usize]));
                    part.uvs.push(((from + to) / 2.0).to_array());
                }
                part.vertices.len() as u32 - 1
            }))
        };
        let [a, b, c] = triangle;
        let found = [middle(a, b), middle(b, c), middle(c, a)];
        // Turned so that the first edge is one that is divided, and the last one isn't if only two are.
        let turns = match found {
            [None, None, None] => {
                indices.extend(triangle);
                continue;
            }
            [Some(_), _, None] | [Some(_), Some(_), Some(_)] => 0,
            [None, Some(_), _] => 1,
            [Some(_), None, Some(_)] => 2,
            [None, None, Some(_)] => 2,
        };
        let turned = |index: usize| (index + turns) % 3;
        let [a, b, c] = [0, 1, 2].map(|index| triangle[turned(index)]);
        match [0, 1, 2].map(|index| found[turned(index)]) {
            [Some(ab), Some(bc), Some(ca)] => {
                indices.extend([a, ab, ca, ab, b, bc, ca, bc, c, ab, bc, ca]);
            }
            [Some(ab), Some(bc), None] => indices.extend([ab, b, bc, a, ab, bc, a, bc, c]),
            [Some(ab), ..] => indices.extend([a, ab, c, ab, b, c]),
            _ => unreachable!("the first edge is divided"),
        }
    }
    part.indices = indices;
    !middles.is_empty()
}

/// Lets the points face the way that the moved surface does. Edges that were sharp stay sharp.
fn turn_normals(parts: &mut [Mesh], group_of: &[u32], groups: usize) {
    let mut own = vec![Vec3::ZERO; group_of.len()];
    let mut first = 0;
    for part in parts.iter() {
        for &triangle in part.indices.as_chunks::<3>().0 {
            let [a, b, c] = triangle.map(|i| Vec3::from(part.vertices[i as usize].position));
            // Longer for larger triangles, which count more.
            let normal = (b - a).cross(c - a);
            for index in triangle {
                own[first + index as usize] += normal;
            }
        }
        first += part.vertices.len();
    }
    let before = parts.iter().flat_map(|part| &part.vertices);
    let before: Vec<_> = before.map(|vertex| Vec3::from(vertex.normal)).collect();
    // The points of each group, one after the other.
    let mut starts = vec![0u32; groups + 1];
    for &group in group_of {
        starts[group as usize + 1] += 1;
    }
    for group in 0..groups {
        starts[group + 1] += starts[group];
    }
    let mut next = starts.clone();
    let mut members = vec![0u32; group_of.len()];
    for (index, &group) in group_of.iter().enumerate() {
        members[next[group as usize] as usize] = index as u32;
        next[group as usize] += 1;
    }
    let mut vertices = parts.iter_mut().flat_map(|part| &mut part.vertices);
    for (index, vertex) in vertices.by_ref().enumerate() {
        let group = group_of[index] as usize;
        let beside = &members[starts[group] as usize..starts[group + 1] as usize];
        let smooth = beside.iter().map(|&other| other as usize);
        let smooth = smooth.filter(|&other| before[other].dot(before[index]) > 0.7);
        let sum: Vec3 = smooth.map(|other| own[other]).sum();
        vertex.normal = sum.normalize_or(before[index]).to_array();
    }
}

#[cfg(test)]
mod tests {
    use glam::vec3;

    use super::*;
    use crate::{material_graph::Value, mesh};

    fn graph(kind: Kind, output: &str) -> (Graph, u32) {
        let mut graph = Graph::default();
        let node = graph.add(kind, [0.0; 2]).unwrap();
        graph.connect(node, output, 1, "displacement").unwrap();
        (graph, node)
    }

    fn order(graph: &Graph, mesh: Mesh) -> Order<'_> {
        Order {
            meshes: vec![Arc::new(mesh)],
            material: 1,
            graph,
            transform: Mat4::IDENTITY,
            is_preview: false,
        }
    }

    /// How many edges have only one triangle, if points in the same place are one.
    fn open_edges(mesh: &Mesh) -> usize {
        let mut edges: HashMap<[[u32; 3]; 2], i32> = HashMap::new();
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let place = |i: usize| {
                let position = mesh.vertices[triangle[i % 3] as usize].position;
                position.map(|part| (part + 0.0).to_bits())
            };
            for i in 0..3 {
                let (a, b) = (place(i), place(i + 1));
                if a != b {
                    *edges.entry([a.min(b), a.max(b)]).or_default() += if a < b { 1 } else { -1 };
                }
            }
        }
        edges.values().filter(|sum| **sum != 0).count()
    }

    #[test]
    fn copies_share_a_shape() {
        let (graph, _) = graph(Kind::Constant, "out");
        let cache = Cache::default();
        let mut order = order(&graph, mesh::cube());
        let mut made = Vec::new();
        for i in 0..50 {
            let turn = glam::Quat::from_euler(glam::EulerRot::XYZ, i as f32, i as f32 * 0.7, 0.3);
            let size = Vec3::new(1.0, 0.37, 2.2);
            order.transform = Mat4::from_scale_rotation_translation(size, turn, Vec3::X * i as f32);
            made.push(cache.displace(&order, &|_| None).unwrap());
        }
        assert!(made.iter().all(|own| Arc::ptr_eq(&own[0], &made[0][0])));
        // Also after many previews.
        for _ in 0..=KEPT {
            cache.start(true);
        }
        let again = cache.displace(&order, &|_| None).unwrap();
        assert!(Arc::ptr_eq(&again[0], &made[0][0]));

        let sizes =
            (0..1000).map(|i| shared_scale(Mat4::from_scale(Vec3::splat(0.5 + i as f32 / 1000.0))));
        let mut sizes: Vec<_> = sizes.map(|size| rounded(scale_of(size)).x).collect();
        sizes.dedup();
        assert!(sizes.len() <= 5, "{sizes:?}");
    }

    #[test]
    fn a_surface_moves_without_cracks() {
        let (mut graph, _) = graph(Kind::Noise, "out");
        graph.displacement.height = 0.1;
        graph.displacement.detail = 20.0;
        for shape in [mesh::cube(), mesh::sphere(32), mesh::torus(64, 0.25)] {
            assert_eq!(open_edges(&shape), 0);
            let cache = Cache::default();
            let made = cache.displace(&order(&graph, shape), &|_| None).unwrap();
            assert_eq!(open_edges(&made[0]), 0);
            let count = made[0].indices.len() / 3;
            assert!((9_000..45_000).contains(&count), "{count} triangles");
            assert!(made[0].vertices.iter().all(|vertex| {
                let normal = Vec3::from(vertex.normal);
                (normal.length() - 1.0).abs() < 1e-3
            }));
            assert!(!made[0].lods.is_empty());
        }
    }

    #[test]
    fn the_height_is_in_meters() {
        let (mut graph, node) = graph(Kind::Constant, "out");
        graph.set(node, "value", Value::Number(1.0)).unwrap();
        graph.displacement.height = 0.4;
        graph.displacement.detail = 1.0;
        let cache = Cache::default();
        let order = Order {
            transform: Mat4::from_scale(vec3(5.0, 2.0, 5.0)),
            ..order(&graph, mesh::plane())
        };
        let made = cache.displace(&order, &|_| None).unwrap();
        for vertex in &made[0].vertices {
            // Half of the way up, because 0.5 stays where it is.
            assert!((vertex.position[1] * 2.0 - 0.2).abs() < 1e-5);
            assert!(vertex.normal[1] > 0.999);
        }
    }

    #[test]
    fn it_is_only_done_again_if_something_changes() {
        let (graph, node) = graph(Kind::Constant, "out");
        let cache = Cache::default();
        let mut order = order(&graph, mesh::plane());
        let first = cache.displace(&order, &|_| None).unwrap();
        let is_first =
            |order: &Order| Arc::ptr_eq(&cache.displace(order, &|_| None).unwrap()[0], &first[0]);
        // It is the same anywhere.
        order.transform = Mat4::from_translation(Vec3::X);
        assert!(is_first(&order));
        let mut other = graph.clone();
        other.set(node, "value", Value::Number(0.9)).unwrap();
        cache.hurry(true);
        order.graph = &other;
        assert!(is_first(&order));
        assert!(cache.hurry(false), "it has to catch up");
        assert!(!is_first(&order) && !cache.hurry(false));
        let mut none = graph.clone();
        none.displacement.height = 0.0;
        order.graph = &none;
        assert!(cache.displace(&order, &|_| None).is_none());
    }
}
