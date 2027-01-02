//! Vertex data: the built-in shapes, and what imported models are made of.

use std::{
    collections::HashMap,
    f32::consts::{PI, TAU},
};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3, vec3};

use crate::{faces::Shape, foliage, random::Random, skeleton::SkinVertex};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

#[derive(Clone, Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// Where each vertex is on the images of its material. Empty if there are none.
    pub uvs: Vec<[f32; 2]>,
    /// What each vertex is before its bones move it. Empty if it has none. `vertices` are where the
    /// bones hold them when nothing plays.
    pub skin: Vec<SkinVertex>,
    /// What the points of `skin` can go towards, such as a smile.
    pub shapes: Vec<Shape>,
    /// What the file calls its material, to tell the parts of a model apart. Can be empty.
    pub name: String,
    /// Drawn from behind as well, for thin things such as leaves.
    pub two_sided: bool,
    /// The color of its material has holes, such as the space between needles.
    pub cutout: bool,
    /// Images repeat on it every meter, whatever its size, instead of being stretched over it.
    /// Then `uvs` are either empty or have the side of a box that each vertex belongs to, as
    /// `image_place` in common.wgsl reads them.
    pub tiled: bool,
    /// Simpler versions have the same edge, so that they fit to other meshes beside it.
    pub keeps_edge: bool,
    /// How many vertices each leaf or blade has, if the mesh is made of many loose ones.
    piece: Option<usize>,
    /// How many vertices it had before it got simpler versions. Some of those add their own.
    own_vertices: Option<usize>,
    /// Simpler versions, each simpler than the one before it.
    pub lods: Vec<Lod>,
}

/// A simpler version of a mesh. It uses the vertices of that mesh.
#[derive(Clone)]
pub struct Lod {
    pub indices: Vec<u32>,
    /// How far its surface can be from the real one.
    pub error: f32,
}

/// The simpler versions a mesh can have. Must fit in `MeshInfo` of visibility.rs with the mesh itself.
pub const MAX_LODS: usize = 9;
/// Only a mesh that still has more triangles than `MANY` gets more simpler versions than this. For
/// others, the last ones save little and can be told apart.
const USUAL_LODS: usize = 5;
const MANY: usize = 4000;

/// Whether a mesh that has this many simpler versions gets another one. `triangles` are those of the
/// last one.
pub fn gets_simpler(lods: usize, triangles: usize) -> bool {
    let most = if triangles > MANY {
        MAX_LODS
    } else {
        USUAL_LODS
    };
    lods < most && triangles / 2 >= FEWEST_TRIANGLES
}
/// Simplifying even smaller meshes gains nothing.
const FEWEST_TRIANGLES: usize = 24;

impl Mesh {
    /// From points and the directions they face.
    pub fn new(
        points: impl IntoIterator<Item = (Vec3, Vec3)>,
        indices: Vec<u32>,
        uvs: Option<Vec<[f32; 2]>>,
    ) -> Self {
        let mut mesh = Self {
            indices,
            uvs: uvs.unwrap_or_default(),
            ..Self::default()
        };
        for (position, normal) in points {
            mesh.vertex(position, normal);
        }
        mesh
    }

    fn vertex(&mut self, position: Vec3, normal: Vec3) -> u32 {
        self.vertices.push(Vertex {
            position: position.to_array(),
            normal: normal.to_array(),
        });
        self.vertices.len() as u32 - 1
    }

    /// Two counter-clockwise triangles facing `normal`, centered on `center`.
    fn quad(&mut self, center: Vec3, normal: Vec3, half_size: f32) {
        let u = normal.any_orthonormal_vector() * half_size;
        let v = normal.cross(u);
        let [a, b, c, d] =
            [-u - v, u - v, u + v, -u + v].map(|offset| self.vertex(center + offset, normal));
        self.indices.extend([a, b, c, a, c, d]);
    }

    /// Joins a grid of vertices, `columns + 1` in each row, into triangles.
    fn grid(&mut self, first: u32, rows: u32, columns: u32) {
        for row in 0..rows {
            for column in 0..columns {
                let a = first + row * (columns + 1) + column;
                let below = a + columns + 1;
                self.indices
                    .extend([a, below, below + 1, a, below + 1, a + 1]);
            }
        }
    }

    /// A tube between two points. `radii` are its thickness at each end.
    fn tube(&mut self, from: Vec3, to: Vec3, radii: [f32; 2], sides: u32) {
        let axis = (to - from).normalize();
        let u = axis.any_orthonormal_vector();
        let v = axis.cross(u);
        let first = self.vertices.len() as u32;
        for (center, radius) in [(to, radii[1]), (from, radii[0])] {
            for side in 0..=sides {
                let (sin, cos) = around(side, sides);
                let out = u * cos + v * sin;
                self.vertex(center + out * radius, out);
                let end = if center == to { 0.0 } else { 1.0 };
                self.uvs.push([side as f32 / sides as f32, end]);
            }
        }
        self.grid(first, 1, sides);
    }

    /// Puts its vertices where the bones that it follows are. `skin` is its own, or how its shapes change
    /// that.
    pub fn follow(&mut self, skin: &[SkinVertex], joints: &[Mat4]) {
        bend(&mut self.vertices, skin, joints);
        let first = self.skin.first().map(|skin| skin.joints[0] as usize);
        if first.is_some_and(|joint| joints[joint].determinant() < 0.0) {
            // A mirrored mesh would be inside out.
            for triangle in self.indices.as_chunks_mut::<3>().0 {
                triangle.swap(1, 2);
            }
        }
    }

    /// Repeats images on it every meter if it doesn't say where they go, as with some tree trunks in
    /// files. Without this, all of it would have the color of one corner of the image.
    ///
    /// With `has_images`, all corners of a triangle get the same side of a box, so that no image is
    /// torn. That takes more vertices and makes simpler versions worse, so others go without:
    /// an image that they get later can be torn where their sides meet.
    pub fn tile_without_uvs(&mut self, has_images: bool) {
        if !self.uvs.is_empty() {
            return;
        }
        if !self.skin.is_empty() {
            // Images would swim over it as it moves, so they get their places now.
            self.uvs = self.vertices.iter().map(box_place).collect();
            return;
        }
        self.tiled = true;
        if !has_images {
            return;
        }
        let old = std::mem::take(&mut self.vertices);
        let mut known = HashMap::new();
        for triangle in self.indices.as_chunks_mut::<3>().0 {
            // Not from its own direction, which changes too often on a rough surface.
            let normals = triangle.map(|index| Vec3::from(old[index as usize].normal));
            let side = side_of(normals.into_iter().sum());
            for index in triangle {
                *index = *known.entry((*index, side)).or_insert_with(|| {
                    self.vertices.push(old[*index as usize]);
                    self.uvs.push([side as f32, 0.0]);
                    self.vertices.len() as u32 - 1
                });
            }
        }
    }

    /// Adds simpler versions for when the mesh is far away, each with half the triangles.
    pub fn with_lods(mut self) -> Self {
        self.own_vertices = Some(self.vertices.len());
        if let Some(piece) = self.piece {
            self.thin_out(piece);
        } else if self.cutout && self.skin.is_empty() && foliage::add_lods(&mut self) {
            // Simplifying it as one surface would make most leaves vanish.
        } else if !self.cutout {
            // Holes would move, so a surface with holes stays as it is.
            self.simplify();
        }
        self
    }

    /// True if only the places and directions of its points differ from another one, also in its simpler
    /// versions.
    pub fn has_triangles_of(&self, other: &Self) -> bool {
        self.vertices.len() == other.vertices.len()
            && [self.cutout, self.two_sided, self.tiled]
                == [other.cutout, other.two_sided, other.tiled]
            && self.skin.is_empty()
            && other.skin.is_empty()
            && self.uvs == other.uvs
            && self.indices == other.indices
            && self.lods.len() == other.lods.len()
            && (self.lods.iter().zip(&other.lods))
                .all(|(a, b)| a.error == b.error && a.indices == b.indices)
    }

    /// The simpler versions of another mesh that has the same triangles, if they fit. That is quick, and
    /// good enough while it is being shaped.
    pub fn with_lods_of(mut self, other: &Self) -> Self {
        let count = self.vertices.len();
        if other.vertices.len() != count || other.indices != self.indices {
            return self.with_lods();
        }
        self.own_vertices = Some(count);
        self.lods.clone_from(&other.lods);
        self
    }

    /// True if it is made of many loose leaves or blades.
    pub fn is_loose(&self) -> bool {
        self.piece.is_some()
    }

    /// Takes the simpler versions away again, to use less memory.
    pub fn without_lods(mut self) -> Self {
        let count = self.own_vertices().len();
        self.vertices.truncate(count);
        self.uvs.truncate(count);
        self.lods.clear();
        self
    }

    /// Its vertices without those that only simpler versions use.
    pub fn own_vertices(&self) -> &[Vertex] {
        &self.vertices[..self.own_vertices.unwrap_or(self.vertices.len())]
    }

    fn simplify(&mut self) {
        let positions: &[u8] = bytemuck::cast_slice(&self.vertices);
        let adapter = meshopt::VertexDataAdapter::new(positions, size_of::<Vertex>(), 0)
            .expect("vertices start with their position");
        let mut options = meshopt::SimplifyOptions::ErrorAbsolute;
        if self.keeps_edge {
            options |= meshopt::SimplifyOptions::LockBorder;
        }
        let ways = self.ways_of_bones();
        let mut count = self.indices.len();
        while gets_simpler(self.lods.len(), count / 3) {
            let mut error = 0.0;
            // Always from the original, so that errors don't add up.
            let indices = meshopt::simplify_with_attributes_and_locks(
                &self.indices,
                &adapter,
                bytemuck::cast_slice(&ways),
                if ways.is_empty() { &[] } else { &[1.0; 3] },
                size_of::<Vec3>(),
                &vec![false; self.vertices.len()],
                count / 6 * 3,
                f32::MAX,
                options,
                Some(&mut error),
            );
            // Some shapes can't get much simpler.
            if indices.is_empty() || indices.len() * 4 > count * 3 {
                break;
            }
            count = indices.len();
            self.lods.push(Lod { indices, error });
        }
    }

    /// How far each vertex goes if every bone moves another way, against the size of the mesh. An arm
    /// that is straight now needs its elbow once it bends, so simpler versions have to keep this too. The
    /// same goes for the shapes of a face.
    fn ways_of_bones(&self) -> Vec<Vec3> {
        const WAY: f32 = 0.15;
        let random = &mut Random::new(1);
        let joints = self.skin.iter().flat_map(|vertex| vertex.joints).max();
        let mut side = || random.between(-WAY, WAY);
        let ways: Vec<_> = (0..=joints.unwrap_or(0))
            .map(|_| vec3(side(), side(), side()))
            .collect();
        let bent = self.skin.iter().map(|vertex| {
            let pairs = vertex.joints.into_iter().zip(vertex.weights);
            let pairs = pairs.map(|(joint, weight)| ways[joint as usize] * f32::from(weight));
            pairs.sum::<Vec3>() / f32::from(u16::MAX)
        });
        let mut bent: Vec<_> = bent.collect();
        let start = [Vec3::INFINITY, Vec3::NEG_INFINITY];
        let [low, high] = (self.skin.iter()).fold(start, |[low, high], vertex| {
            let position = vertex.position.into();
            [low.min(position), high.max(position)]
        });
        let size = (high - low).max_element().max(1e-6);
        for shape in &self.shapes {
            let strength = random.between(0.5, 1.0) / size;
            for one in &shape.moves {
                bent[one.vertex as usize] += one.position * strength;
            }
        }
        bent
    }

    /// Keeps half of the pieces each time, and makes them larger so that they cover as much as
    /// before. From "Stochastic Simplification of Aggregate Detail" (Cook et al., 2007).
    fn thin_out(&mut self, piece: usize) {
        let pieces = self.vertices.len() / piece;
        let indices_each = self.indices.len() / pieces;
        let size = (0..pieces).map(|i| self.piece_size(i, piece)).sum::<f32>() / pieces as f32;
        for level in 1..=USUAL_LODS {
            let step = 1 << level;
            if pieces / step < FEWEST_TRIANGLES {
                break;
            }
            let growth = (step as f32).sqrt();
            let mut indices = Vec::new();
            for kept in (0..pieces).step_by(step) {
                let first = self.vertices.len() as u32;
                let old = kept * piece;
                let center = self.piece_center(kept, piece);
                for i in old..old + piece {
                    let vertex = self.vertices[i];
                    let position = Vec3::from(vertex.position);
                    let larger = center + (position - center) * growth;
                    self.vertex(larger, vertex.normal.into());
                    self.uvs.extend(self.uvs.get(i).copied());
                }
                let range = kept * indices_each..(kept + 1) * indices_each;
                let moved = |index: &u32| index - old as u32 + first;
                indices.extend(self.indices[range].iter().map(moved));
            }
            let error = size * growth * foliage::THINNING_ERROR;
            self.lods.push(Lod { indices, error });
        }
    }

    fn piece_center(&self, index: usize, piece: usize) -> Vec3 {
        let corners = &self.vertices[index * piece..(index + 1) * piece];
        corners.iter().map(|v| Vec3::from(v.position)).sum::<Vec3>() / piece as f32
    }

    /// How far the corners of a piece are from its center.
    fn piece_size(&self, index: usize, piece: usize) -> f32 {
        let center = self.piece_center(index, piece);
        let corners = &self.vertices[index * piece..(index + 1) * piece];
        let distance = |v: &Vertex| center.distance(v.position.into());
        corners.iter().map(distance).fold(0.0, f32::max)
    }

    /// Without simpler versions, and with every vertex where its bones move it. `skin` is its own, or how
    /// its shapes change that.
    pub fn bent(&self, skin: &[SkinVertex], joints: &[Mat4]) -> Self {
        let mut vertices = self.own_vertices().to_vec();
        bend(&mut vertices, skin, joints);
        Self {
            uvs: self.uvs[..self.uvs.len().min(vertices.len())].to_vec(),
            vertices,
            indices: self.indices.clone(),
            skin: Vec::new(),
            shapes: Vec::new(),
            lods: Vec::new(),
            name: self.name.clone(),
            ..*self
        }
    }

    /// How far a ray goes until it hits the mesh, in lengths of `along`. From "Fast, Minimum Storage
    /// Ray/Triangle Intersection" (Möller and Trumbore, 1997).
    pub fn hit(&self, from: Vec3, along: Vec3) -> Option<f32> {
        self.hit_triangle(from, along).map(|(_, distance)| distance)
    }

    /// Also which triangle that is.
    pub fn hit_triangle(&self, from: Vec3, along: Vec3) -> Option<(usize, f32)> {
        const EDGE: f32 = 1e-4;
        let mut nearest: Option<(usize, f32)> = None;
        for (index, triangle) in self.indices.as_chunks::<3>().0.iter().enumerate() {
            let corner = |i: usize| Vec3::from(self.vertices[triangle[i] as usize].position);
            let (a, ab, ac) = (corner(0), corner(1) - corner(0), corner(2) - corner(0));
            let across = along.cross(ac);
            let scale = 1.0 / ab.dot(across);
            let u = (from - a).dot(across) * scale;
            let turned = (from - a).cross(ab);
            let v = along.dot(turned) * scale;
            let distance = ac.dot(turned) * scale;
            // A bit more than the triangle, or a ray could slip through between two of them.
            let is_hit = u.min(v) >= -EDGE && u + v <= 1.0 + EDGE && distance > 0.0;
            if is_hit && nearest.is_none_or(|(_, nearest)| distance < nearest) {
                nearest = Some((index, distance));
            }
        }
        nearest
    }

    /// How many bytes its vertices, and all its indices, take on the graphics card.
    pub fn bytes(&self) -> [u64; 2] {
        let indices = self.lods.iter().map(|lod| lod.indices.len()).sum::<usize>();
        [
            size_of_val(&self.vertices[..]) as u64,
            ((self.indices.len() + indices) * size_of::<u32>()) as u64,
        ]
    }

    /// The lowest and highest corner of a box around the mesh.
    pub fn corners(&self) -> [Vec3; 2] {
        let start = [Vec3::INFINITY, Vec3::NEG_INFINITY];
        self.own_vertices()
            .iter()
            .fold(start, |[low, high], vertex| {
                let position = Vec3::from_array(vertex.position);
                [low.min(position), high.max(position)]
            })
    }

    /// The center and radius of a ball around the mesh and its simpler versions.
    pub fn bounds(&self) -> (Vec3, f32) {
        let points = || self.vertices.iter().map(|v| Vec3::from(v.position));
        let low = points().fold(Vec3::INFINITY, Vec3::min);
        let high = points().fold(Vec3::NEG_INFINITY, Vec3::max);
        let center = (low + high) / 2.0;
        let radius = points().map(|p| p.distance(center)).fold(0.0, f32::max);
        (center, radius)
    }
}

/// Moves vertices to where the bones that they follow are.
fn bend(vertices: &mut [Vertex], skin: &[SkinVertex], joints: &[Mat4]) {
    for (vertex, skin) in vertices.iter_mut().zip(skin) {
        let (position, normal) = skin.moved(joints);
        (vertex.position, vertex.normal) = (position.to_array(), normal.to_array());
    }
}

/// Where an image that repeats every meter is on a vertex, seen from the side that it faces.
fn box_place(vertex: &Vertex) -> [f32; 2] {
    let [x, y, z] = vertex.position;
    match side_of(vertex.normal.into()) / 2 {
        0 => [z, -y],
        1 => [x, z],
        _ => [x, -y],
    }
}

/// The sine and cosine of one of the steps around a circle. The last step is exactly the
/// first one again. If they differed at all, simpler versions of a mesh would have cracks.
fn around(step: u32, steps: u32) -> (f32, f32) {
    ((step % steps) as f32 / steps as f32 * TAU).sin_cos()
}

/// A cube with sides of length 1.
pub fn cube() -> Mesh {
    let mut mesh = Mesh {
        tiled: true,
        ..Default::default()
    };
    for normal in [
        Vec3::X,
        Vec3::NEG_X,
        Vec3::Y,
        Vec3::NEG_Y,
        Vec3::Z,
        Vec3::NEG_Z,
    ] {
        mesh.quad(normal * 0.5, normal, 0.5);
    }
    mesh
}

/// A flat square with sides of length 1, facing up.
pub fn plane() -> Mesh {
    let mut mesh = Mesh {
        tiled: true,
        ..Default::default()
    };
    mesh.quad(Vec3::ZERO, Vec3::Y, 0.5);
    mesh
}

/// An upright square for lamps: what shines, and its back.
pub fn panel() -> [Mesh; 2] {
    [(0.0, Vec3::NEG_Z), (0.001, Vec3::Z)].map(|(behind, normal)| {
        let mut mesh = Mesh::default();
        mesh.quad(Vec3::Z * behind, normal, 0.5);
        mesh
    })
}

/// A ball with radius 1.
pub fn sphere(rings: u32) -> Mesh {
    bumpy_sphere(rings, |_| 1.0)
}

/// A ball whose radius depends on the direction, for rocks and other uneven shapes.
pub fn bumpy_sphere(rings: u32, radius: impl Fn(Vec3) -> f32) -> Mesh {
    let mut mesh = Mesh::default();
    let columns = rings * 2;
    let point = |row: f32, column: f32| {
        let (up_sin, up_cos) = (row / rings as f32 * PI).sin_cos();
        let (around_sin, around_cos) = (column / columns as f32 * TAU).sin_cos();
        let direction = vec3(up_sin * around_sin, up_cos, up_sin * around_cos);
        direction * radius(direction)
    };
    for row in 0..=rings {
        for column in 0..=columns {
            let (r, c) = (row as f32, column as f32);
            let position = match row {
                0 => Vec3::Y * radius(Vec3::Y),
                _ if row == rings => Vec3::NEG_Y * radius(Vec3::NEG_Y),
                _ => point(r, (column % columns) as f32),
            };
            // The surface direction from its neighbours, or straight out at the poles.
            let r = r.clamp(0.01, rings as f32 - 0.01);
            let down = point(r + 0.01, c) - point(r - 0.01, c);
            let along = point(r, c + 0.01) - point(r, c - 0.01);
            let normal = down.cross(along).normalize_or(position.normalize());
            mesh.vertex(position, normal);
            // Twice around, or images would be stretched to the sides.
            mesh.uvs
                .push([c * 2.0 / columns as f32, row as f32 / rings as f32]);
        }
    }
    mesh.grid(0, rings, columns);
    mesh
}

/// A ring with radius 1. `thickness` is the radius of the tube.
pub fn torus(rings: u32, thickness: f32) -> Mesh {
    let mut mesh = Mesh::default();
    let sides = rings / 2;
    for ring in 0..=rings {
        let (sin, cos) = around(ring, rings);
        let out = vec3(cos, 0.0, sin);
        for side in 0..=sides {
            let (side_sin, side_cos) = around(side, sides);
            let normal = out * side_cos + Vec3::Y * side_sin;
            mesh.vertex(out + normal * thickness, normal);
            // It is about four times as long as it is around.
            mesh.uvs
                .push([ring as f32 * 4.0 / rings as f32, side as f32 / sides as f32]);
        }
    }
    mesh.grid(0, rings, sides);
    // The grid runs the other way around here.
    mesh.indices
        .as_chunks_mut::<3>()
        .0
        .iter_mut()
        .for_each(|triangle| triangle.swap(1, 2));
    mesh
}

/// An upright post with radius 1 and height 1, standing on the origin.
pub fn post(sides: u32) -> Mesh {
    let mut mesh = Mesh::default();
    mesh.tube(Vec3::ZERO, Vec3::Y, [1.0, 1.0], sides);
    mesh
}

/// A film camera about 1 long with two reels, which looks along -z from the front of its lens. The
/// light parts, and the dark ones.
pub fn camera() -> [Mesh; 2] {
    let (mut light, mut dark) = (Mesh::default(), Mesh::default());
    let (low, high) = (vec3(-0.17, -0.21, 0.32), vec3(0.17, 0.21, 0.92));
    for normal in Vec3::AXES.into_iter().flat_map(|axis| [axis, -axis]) {
        let u = normal.any_orthonormal_vector();
        let v = normal.cross(u);
        let [a, b, c, d] = [-u - v, u - v, u + v, -u + v].map(|corner| {
            let place = (normal + corner + 1.0) / 2.0;
            light.vertex(low + (high - low) * place, normal)
        });
        light.indices.extend([a, b, c, a, c, d]);
    }
    let cylinder = |mesh: &mut Mesh, from: Vec3, to: Vec3, radii: [f32; 2], sides| {
        mesh.tube(from, to, radii, sides);
        // Its ends, as very flat cones.
        let out = (to - from).normalize() * 1e-3;
        mesh.tube(to, to + out, [radii[1], 0.0], sides);
        mesh.tube(from, from - out, [radii[0], 0.0], sides);
    };
    for (z, radius) in [(0.44, 0.2), (0.84, 0.24)] {
        let place = |x: f32| vec3(x, 0.19 + radius, z);
        cylinder(&mut light, place(-0.08), place(0.08), [radius; 2], 28);
        cylinder(&mut dark, place(-0.09), place(0.09), [radius * 0.4; 2], 16);
    }
    let along = |z: f32| vec3(0.0, 0.0, z);
    cylinder(&mut dark, along(0.32), along(0.15), [0.13; 2], 20);
    cylinder(&mut dark, along(0.16), along(0.0), [0.14, 0.24], 4);
    [light, dark]
}

/// The trunk and branches of a tree about 6 high, and a crown of loose leaves.
pub fn tree(random: &mut Random, leaves: u32) -> (Mesh, Mesh) {
    let mut wood = Mesh::default();
    let mut crown = Mesh {
        two_sided: true,
        piece: Some(4),
        ..Default::default()
    };
    wood.tube(Vec3::ZERO, vec3(0.0, 4.6, 0.0), [0.2, 0.07], 10);
    let branches = 14;
    for branch in 0..branches {
        let height = 1.8 + 2.7 * branch as f32 / branches as f32;
        let angle = branch as f32 * 2.4 + random.between(-0.3, 0.3);
        let reach = (5.6 - height) * random.between(0.45, 0.62);
        let from = vec3(0.0, height, 0.0);
        let to = from + vec3(angle.cos() * reach, reach * 0.55, angle.sin() * reach);
        wood.tube(from, to, [0.055, 0.015], 5);
        for _ in 0..leaves / branches {
            let along = random.between(0.35, 1.1);
            let spread = random.direction() * random.unit().sqrt() * 0.65;
            leaf(&mut crown, from.lerp(to, along) + spread, random);
        }
    }
    (wood, crown)
}

/// One leaf: a diamond of two triangles.
fn leaf(mesh: &mut Mesh, center: Vec3, random: &mut Random) {
    let normal = (random.direction() + Vec3::Y * 0.8).normalize();
    let turn = Quat::from_axis_angle(normal, random.between(0.0, TAU));
    let along = turn * normal.any_orthonormal_vector() * 0.13;
    let across = normal.cross(along) * 0.55;
    let [a, b, c, d] =
        [-along, -across, along, across].map(|offset| mesh.vertex(center + offset, normal));
    mesh.uvs
        .extend([[0.5, 1.0], [0.0, 0.5], [0.5, 0.0], [1.0, 0.5]]);
    mesh.indices.extend([a, b, c, a, c, d]);
}

/// Blades of grass around the origin, up to about 0.4 high.
pub fn grass(random: &mut Random, blades: u32) -> Mesh {
    let mut mesh = Mesh {
        two_sided: true,
        piece: Some(3),
        ..Default::default()
    };
    for _ in 0..blades {
        let angle = random.between(0.0, TAU);
        let distance = random.unit().sqrt() * 0.5;
        let root = vec3(angle.cos(), 0.0, angle.sin()) * distance;
        let lean = random.direction() * vec3(0.14, 0.0, 0.14);
        let tip = root + lean + Vec3::Y * random.between(0.18, 0.4);
        let side = random.direction().cross(Vec3::Y).normalize_or(Vec3::X) * 0.014;
        let normal = side.cross(tip - root).normalize();
        let [a, b, c] = [root - side, root + side, tip].map(|p| mesh.vertex(p, normal));
        mesh.uvs.extend([[0.0, 1.0], [1.0, 1.0], [0.5, 0.0]]);
        mesh.indices.extend([a, b, c]);
    }
    mesh
}

/// The side of a box that a face is most like, counted from 1: x, -x, y, -y, z and -z. All corners
/// of a face get their images from the same side, or they would be torn apart.
pub fn side_of(normal: Vec3) -> u32 {
    let sizes = normal.abs();
    let axis = match () {
        () if sizes.y > sizes.x.max(sizes.z) => 1,
        () if sizes.x > sizes.z => 0,
        () => 2,
    };
    axis * 2 + 1 + u32::from(normal[axis as usize] < 0.0)
}

/// How far a ray goes until it is in a box, in lengths of `along`.
pub fn hit_box(from: Vec3, along: Vec3, [low, high]: [Vec3; 2]) -> Option<f32> {
    let (a, b) = ((low - from) / along, (high - from) / along);
    // Straight along a side, 0 / 0 would be no number, and the ray would miss a box that it touches.
    let stays = along.cmpeq(Vec3::ZERO) & from.cmpge(low) & from.cmple(high);
    let enter = Vec3::select(stays, Vec3::NEG_INFINITY, a.min(b)).max_element();
    let leave = Vec3::select(stays, Vec3::INFINITY, a.max(b)).min_element();
    (enter <= leave && leave > 0.0).then_some(enter.max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rays_along_a_side_hit_the_box() {
        let sides = [Vec3::NEG_ONE, Vec3::ONE];
        for x in [-1.0, 0.0, 1.0] {
            for z in [-1.0, 1.0] {
                let from = Vec3::new(x, 5.0, z);
                assert_eq!(hit_box(from, Vec3::NEG_Y, sides), Some(4.0));
                assert_eq!(hit_box(from, Vec3::Y, sides), None);
                assert_eq!(
                    hit_box(from * Vec3::new(1.1, 1.0, 1.1), Vec3::NEG_Y, sides),
                    None
                );
            }
        }
    }

    #[test]
    fn simpler_versions_get_smaller_and_less_exact() {
        let (_, crown) = tree(&mut Random::new(1), 1000);
        for mesh in [sphere(24).with_lods(), crown.with_lods()] {
            assert!(mesh.lods.len() >= 3);
            let mut previous = (mesh.indices.len(), 0.0);
            for lod in &mesh.lods {
                assert!(lod.indices.len() < previous.0 && lod.error > previous.1);
                let count = mesh.vertices.len() as u32;
                assert!(lod.indices.iter().all(|index| *index < count));
                previous = (lod.indices.len(), lod.error);
            }
        }
        assert!(cube().with_lods().lods.is_empty());
    }

    #[test]
    fn triangles_face_the_way_their_normals_point() {
        let mut random = Random::new(1);
        let rock = bumpy_sphere(12, |d| 1.0 + 0.2 * (d.x * 3.0).sin());
        let (wood, crown) = tree(&mut random, 100);
        for mesh in [
            cube(),
            plane(),
            sphere(8),
            rock,
            torus(16, 0.3),
            post(8),
            wood,
            crown,
            grass(&mut random, 20),
        ] {
            for triangle in mesh.indices.chunks(3) {
                let corners = [0, 1, 2].map(|i| mesh.vertices[triangle[i] as usize]);
                let [a, b, c] = corners.map(|vertex| Vec3::from(vertex.position));
                let normals: Vec3 = corners.map(|v| Vec3::from(v.normal)).into_iter().sum();
                let facing = (b - a).cross(c - a);
                // The triangles that meet at a pole have no size.
                assert!(facing.length() < 1e-6 || facing.dot(normals) > 0.0);
            }
        }
    }

    #[test]
    fn no_triangle_of_a_tiled_mesh_is_on_two_sides_of_a_box() {
        let mut round = sphere(24);
        round.uvs.clear();
        let triangles = round.indices.len();
        round.tile_without_uvs(true);
        assert!(round.tiled);
        assert_eq!(round.indices.len(), triangles);
        assert_eq!(round.uvs.len(), round.vertices.len());
        for triangle in round.indices.as_chunks::<3>().0 {
            let [a, b, c] = triangle.map(|index| round.uvs[index as usize]);
            assert!(a == b && b == c);
        }
    }
}
