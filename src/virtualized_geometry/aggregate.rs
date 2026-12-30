//! Clusters of meshes made of many loose pieces, such as twigs and blades of grass.
//!
//! Simplifying such a mesh as one surface makes most of it vanish. So here each piece is simplified
//! on its own, and once that is more visible than leaving pieces out, every second piece goes and
//! the others grow to cover as much as before. That part is "Stochastic Simplification of Aggregate
//! Detail" (Cook et al., 2007). Loose pieces share no edges, so there can't be cracks between clusters.

use std::collections::HashMap;

use glam::Vec3;

use super::{ClusterData, Clusters, TRIANGLES};
use crate::{
    foliage::{LARGE, THINNING_ERROR},
    mesh::{Mesh, Vertex},
};

/// How many neighbouring clusters are simplified together.
const GROUP: usize = 8;
/// A mesh of fewer pieces, or of larger ones, is simplified as a surface.
const FEWEST_PIECES: usize = 8;
const LARGEST_AVERAGE: usize = 64;
/// Simplifying even fewer triangles gains nothing.
const FEWEST_TRIANGLES: usize = 16;

#[derive(Clone)]
struct Piece {
    /// Its vertices, among those of the mesh and then `Clusters::vertices`.
    numbers: Vec<u32>,
    /// Three for each triangle, into `numbers`.
    corners: Vec<u8>,
    center: Vec3,
    radius: f32,
    /// It is only a part of a larger piece, so its edges have to stay where they are.
    is_part: bool,
    /// A part, or much larger than the others, such as a branch. It is never left out or enlarged.
    keep: bool,
}

impl Piece {
    /// From triangles of the mesh. There must be few enough for one cluster.
    fn new(mesh: &Mesh, indices: &[u32], is_part: bool) -> Self {
        let (numbers, corners) = meshopt::clod_local_indices(indices);
        let place = |number: &u32| Vec3::from(mesh.vertices[*number as usize].position);
        let center = numbers.iter().map(place).sum::<Vec3>() / numbers.len() as f32;
        let distances = numbers.iter().map(|number| place(number).distance(center));
        Self {
            radius: distances.fold(0.0, f32::max),
            center,
            numbers,
            corners,
            is_part,
            keep: is_part,
        }
    }

    fn triangles(&self) -> usize {
        self.corners.len() / 3
    }

    fn vertices(&self, all: &Vertices) -> Vec<Vertex> {
        self.numbers
            .iter()
            .map(|number| all.get(*number).0)
            .collect()
    }

    /// Half as many triangles, if possible, and how far they are from the piece as it is now.
    fn simpler(&self, all: &Vertices) -> (Self, f32) {
        let indices: Vec<u32> = self
            .corners
            .iter()
            .map(|corner| u32::from(*corner))
            .collect();
        let vertices = self.vertices(all);
        let bytes: &[u8] = bytemuck::cast_slice(&vertices);
        let adapter = meshopt::VertexDataAdapter::new(bytes, size_of::<Vertex>(), 0)
            .expect("vertices start with their position");
        let mut options = meshopt::SimplifyOptions::ErrorAbsolute;
        if self.is_part {
            options |= meshopt::SimplifyOptions::LockBorder;
        }
        let mut error = 0.0;
        let target = (indices.len() / 6 * 3).max(3);
        let new = meshopt::simplify(
            &indices,
            &adapter,
            target,
            f32::MAX,
            options,
            Some(&mut error),
        );
        if new.is_empty() || new.len() == indices.len() {
            return (self.clone(), 0.0);
        }
        let (used, corners) = meshopt::clod_local_indices(&new);
        let simpler = Self {
            numbers: used.iter().map(|&i| self.numbers[i as usize]).collect(),
            corners,
            ..*self
        };
        (simpler, error)
    }

    fn area(&self, all: &Vertices) -> f32 {
        let vertices = self.vertices(all);
        let place = |corner: u8| Vec3::from(vertices[corner as usize].position);
        let triangles = self.corners.as_chunks::<3>().0.iter();
        triangles
            .map(|&[a, b, c]| (place(b) - place(a)).cross(place(c) - place(a)).length() / 2.0)
            .sum()
    }

    fn larger(&self, growth: f32, all: &mut Vertices) -> Self {
        let numbers = (self.numbers.iter())
            .map(|&number| {
                let (mut vertex, uv) = all.get(number);
                let moved = self.center + (Vec3::from(vertex.position) - self.center) * growth;
                vertex.position = moved.to_array();
                all.add(vertex, uv)
            })
            .collect();
        Self {
            numbers,
            corners: self.corners.clone(),
            radius: self.radius * growth,
            ..*self
        }
    }
}

/// The vertices of the mesh, and then those of pieces that have grown.
struct Vertices<'a> {
    mesh: &'a Mesh,
    new: Vec<Vertex>,
    new_uvs: Vec<[f32; 2]>,
}

impl Vertices<'_> {
    fn get(&self, number: u32) -> (Vertex, [f32; 2]) {
        let number = number as usize;
        match number.checked_sub(self.mesh.vertices.len()) {
            Some(new) => (self.new[new], self.new_uvs[new]),
            None => (
                self.mesh.vertices[number],
                self.mesh.uvs.get(number).copied().unwrap_or_default(),
            ),
        }
    }

    fn add(&mut self, vertex: Vertex, uv: [f32; 2]) -> u32 {
        self.new.push(vertex);
        self.new_uvs.push(uv);
        (self.mesh.vertices.len() + self.new.len() - 1) as u32
    }
}

/// The triangles of each piece that is not connected to any other.
fn pieces(mesh: &Mesh) -> Vec<Vec<u32>> {
    // The first vertex at each place, and then the first of everything it is connected to.
    let mut places = HashMap::new();
    let mut first: Vec<u32> = (0u32..)
        .zip(&mesh.vertices)
        .map(|(number, vertex)| {
            *places
                .entry(vertex.position.map(f32::to_bits))
                .or_insert(number)
        })
        .collect();
    fn root(first: &mut [u32], mut number: u32) -> u32 {
        while first[number as usize] != number {
            first[number as usize] = first[first[number as usize] as usize];
            number = first[number as usize];
        }
        number
    }
    let triangles = mesh.indices.as_chunks::<3>().0;
    for &[a, b, c] in triangles {
        let [a, b, c] = [a, b, c].map(|number| root(&mut first, number));
        let least = a.min(b).min(c);
        for number in [a, b, c] {
            first[number as usize] = least;
        }
    }
    let mut order = HashMap::new();
    let mut pieces: Vec<Vec<u32>> = Vec::new();
    for triangle in triangles {
        let found = *order
            .entry(root(&mut first, triangle[0]))
            .or_insert_with(|| {
                pieces.push(Vec::new());
                pieces.len() - 1
            });
        pieces[found].extend(triangle);
    }
    pieces
}

/// Sorts pieces so that neighbours in the list are close to each other: along a Z-order curve.
fn sort(pieces: &mut Vec<Piece>) {
    let centers: Vec<[f32; 3]> = pieces.iter().map(|piece| piece.center.to_array()).collect();
    let adapter =
        meshopt::VertexDataAdapter::new(bytemuck::cast_slice(&centers), size_of::<[f32; 3]>(), 0)
            .expect("a center is a position");
    let mut sorted: Vec<_> = meshopt::spatial_sort_remap(&adapter)
        .into_iter()
        .zip(pieces.drain(..))
        .collect();
    sorted.sort_by_key(|(place, _)| *place);
    pieces.extend(sorted.into_iter().map(|(_, piece)| piece));
}

/// Pieces that are drawn together.
struct Cluster {
    pieces: Vec<Piece>,
    own_ball: [f32; 4],
    own_error: f32,
}

/// Fills clusters with neighbouring pieces.
fn pack(pieces: Vec<Piece>, own_ball: [f32; 4], own_error: f32) -> Vec<Cluster> {
    let mut clusters: Vec<Cluster> = Vec::new();
    let mut room = [0; 2];
    for piece in pieces {
        let needed = [piece.triangles(), piece.numbers.len()];
        if needed[0] > room[0] || needed[1] > room[1] {
            clusters.push(Cluster {
                pieces: Vec::new(),
                own_ball,
                own_error,
            });
            room = [TRIANGLES; 2];
        }
        room = [room[0] - needed[0], room[1] - needed[1]];
        let last = clusters.last_mut().expect("just added");
        last.pieces.push(piece);
    }
    clusters
}

/// A ball around balls.
fn around(balls: impl Iterator<Item = (Vec3, f32)> + Clone) -> [f32; 4] {
    let low = balls.clone().fold(Vec3::INFINITY, |low, (center, radius)| {
        low.min(center - radius)
    });
    let high = (balls.clone()).fold(Vec3::NEG_INFINITY, |high, (center, radius)| {
        high.max(center + radius)
    });
    let middle = (low + high) / 2.0;
    let reach = balls.map(|(center, radius)| center.distance(middle) + radius);
    let [x, y, z] = middle.to_array();
    [x, y, z, reach.fold(0.0, f32::max)]
}

fn center_and_radius([x, y, z, radius]: [f32; 4]) -> (Vec3, f32) {
    (Vec3::new(x, y, z), radius)
}

/// A simpler version of pieces, with about half the triangles, and its error. Gives nothing if that
/// is not possible.
fn simplify(pieces: &[Piece], known_error: f32, all: &mut Vertices) -> Option<(Vec<Piece>, f32)> {
    let count = |pieces: &[Piece]| pieces.iter().map(Piece::triangles).sum::<usize>();
    let before = count(pieces);
    if before <= FEWEST_TRIANGLES {
        return None;
    }
    let mut simpler = Vec::new();
    let mut error: f32 = 0.0;
    for piece in pieces {
        let (piece, own) = piece.simpler(all);
        simpler.push(piece);
        error = error.max(own);
    }
    let error = known_error + error;
    let (kept, small): (Vec<Piece>, Vec<Piece>) = pieces.iter().cloned().partition(|p| p.keep);
    let radius = small.iter().map(|piece| piece.radius).sum::<f32>() / small.len().max(1) as f32;
    let thinning = known_error.max(radius * std::f32::consts::SQRT_2 * THINNING_ERROR);
    let shrank = count(&simpler) * 10 <= before * 7;
    if shrank && (error <= thinning || small.len() < 4) {
        return Some((simpler, error));
    }
    if small.len() < 4 {
        return None;
    }
    let area = |pieces: &[Piece], all: &Vertices| pieces.iter().map(|p| p.area(all)).sum::<f32>();
    let half: Vec<Piece> = small.iter().step_by(2).cloned().collect();
    // One large piece among small ones must not make the others huge.
    let growth = (area(&small, all) / area(&half, all).max(1e-12))
        .sqrt()
        .min(2.0);
    // Those that are never left out only get simpler.
    let mut error = thinning;
    let mut out = Vec::new();
    for piece in &kept {
        let (piece, own) = piece.simpler(all);
        out.push(piece);
        error = error.max(known_error + own);
    }
    out.extend(half.iter().map(|piece| piece.larger(growth, all)));
    Some((out, error))
}

/// `None` if the mesh is better simplified as a surface.
pub fn build(mesh: &Mesh) -> Option<Clusters> {
    if !mesh.two_sided && !mesh.cutout {
        return None;
    }
    let loose = pieces(mesh);
    if loose.len() < FEWEST_PIECES || mesh.indices.len() / 3 > loose.len() * LARGEST_AVERAGE {
        return None;
    }
    let mut pieces = Vec::new();
    for indices in &loose {
        let mut unique = indices.clone();
        unique.sort_unstable();
        unique.dedup();
        if indices.len() / 3 <= TRIANGLES && unique.len() <= TRIANGLES {
            pieces.push(Piece::new(mesh, indices, false));
        } else {
            // A triangle never adds more than three vertices.
            let parts = indices.chunks(TRIANGLES / 3 * 3);
            pieces.extend(parts.map(|part| Piece::new(mesh, part, true)));
        }
    }
    let average = pieces.iter().map(|p| p.radius).sum::<f32>() / pieces.len() as f32;
    for piece in &mut pieces {
        piece.keep |= piece.radius > average * LARGE;
    }
    sort(&mut pieces);
    let mut all = Vertices {
        mesh,
        new: Vec::new(),
        new_uvs: Vec::new(),
    };
    let mut out = Clusters::default();
    let mut level = pack(pieces, [0.0; 4], 0.0);
    while !level.is_empty() {
        let mut next = Vec::new();
        for group in level.chunks(GROUP) {
            let pieces: Vec<Piece> = group
                .iter()
                .flat_map(|c| c.pieces.iter().cloned())
                .collect();
            let known = group.iter().map(|c| c.own_error).fold(0.0, f32::max);
            let simpler = simplify(&pieces, known, &mut all);
            let new = simpler.iter().flat_map(|(pieces, _)| pieces);
            // Everything that this replaces is in the ball, so that errors look smaller further
            // up in the hierarchy at every distance.
            let balls = (pieces.iter().chain(new).map(|p| (p.center, p.radius))).chain(
                group
                    .iter()
                    .map(|c| center_and_radius(c.own_ball))
                    .filter(|b| b.1 > 0.0),
            );
            let ball = around(balls);
            let error = simpler.as_ref().map_or(f32::MAX, |(_, error)| *error);
            for cluster in group {
                add(&mut out, cluster, ball, error);
            }
            if let Some((pieces, error)) = simpler {
                next.extend(pack(pieces, ball, error));
            }
        }
        level = next;
    }
    out.vertices = all.new;
    out.uvs = all.new_uvs;
    Some(out)
}

fn add(out: &mut Clusters, cluster: &Cluster, parent_ball: [f32; 4], parent_error: f32) {
    let first = out.data.len() as u32;
    let mut triangles = Vec::new();
    let mut count = 0;
    for piece in &cluster.pieces {
        out.data.extend(&piece.numbers);
        let corners = piece.corners.as_chunks::<3>().0.iter();
        triangles.extend(corners.map(|corners| {
            let [a, b, c] = corners.map(|corner| corner + count);
            u32::from_le_bytes([a, b, c, 0])
        }));
        count = count.wrapping_add(piece.numbers.len() as u8);
    }
    out.clusters.push(ClusterData {
        bounds: around(
            cluster
                .pieces
                .iter()
                .map(|piece| (piece.center, piece.radius)),
        ),
        own_ball: cluster.own_ball,
        parent_ball,
        own_error: cluster.own_error,
        parent_error,
        first,
        counts: (out.data.len() as u32 - first) | ((triangles.len() as u32) << 16),
    });
    out.data.extend(triangles);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{mesh, random::Random};

    #[test]
    fn leaves_cover_as_much_with_fewer_triangles() {
        let (_, crown) = mesh::tree(&mut Random::new(1), 3000);
        let clusters = build(&crown).unwrap();
        assert_eq!(clusters.triangles(0.0), crown.indices.len() / 3);
        let place = |number: u32| match (number as usize).checked_sub(crown.vertices.len()) {
            Some(new) => Vec3::from(clusters.vertices[new].position),
            None => Vec3::from(crown.vertices[number as usize].position),
        };
        let area = |error: f32| {
            let mut sum = 0.0;
            for cluster in clusters.cut(error) {
                let data = &clusters.data[cluster.first as usize..];
                let (numbers, rest) = data.split_at((cluster.counts & 0xffff) as usize);
                for triangle in &rest[..cluster.triangles()] {
                    let [a, b, c, _] = triangle.to_le_bytes();
                    let [a, b, c] = [a, b, c].map(|corner| place(numbers[corner as usize]));
                    sum += (b - a).cross(c - a).length() / 2.0;
                }
            }
            sum
        };
        let mut previous = clusters.triangles(0.0);
        for error in [0.1, 0.2, 0.4] {
            let triangles = clusters.triangles(error);
            assert!(
                triangles > 0 && triangles < previous,
                "{triangles} at {error}"
            );
            let share = area(error) / area(0.0);
            assert!((0.8..1.25).contains(&share), "{share} at {error}");
            previous = triangles;
        }
    }

    #[test]
    fn a_surface_is_not_made_of_loose_pieces() {
        let mut sheet = mesh::sphere(24);
        assert!(build(&sheet).is_none());
        sheet.two_sided = true;
        assert!(build(&sheet).is_none());
    }
}
