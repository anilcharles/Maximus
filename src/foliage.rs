//! Simpler versions of plants: meshes made of many loose pieces, such as leaves and twigs.
//!
//! Simplifying such a mesh as one surface makes most of it vanish. So here each piece is simplified
//! on its own, and once that is more visible than leaving pieces out, every second small piece goes
//! and the other small ones grow to cover as much as before. That part is "Stochastic Simplification of Aggregate
//! Detail" (Cook et al., 2007).

use std::{collections::HashMap, f32::consts::SQRT_2, thread};

use glam::Vec3;

use crate::mesh::{Lod, Mesh, Vertex, gets_simpler};

/// A mesh of fewer pieces, or of larger ones, is not foliage.
const FEWEST_PIECES: usize = 8;
const LARGEST_AVERAGE: usize = 64;
/// How far off it looks when pieces are left out, for each meter of the radius of the pieces.
/// Single pieces are hard to tell apart once they are only a few pixels large.
pub const THINNING_ERROR: f32 = 0.3;
/// Pieces this many times larger than the average, such as branches, are never left out or enlarged.
pub const LARGE: f32 = 3.0;
/// Growing less than this isn't worth the memory, and more in one step would look like other leaves.
const LEAST_GROWTH: f32 = 1.1;
const MOST_GROWTH: f32 = 2.0;

/// Triangles that are connected to each other, but not to the rest of the mesh.
#[derive(Clone, Default)]
struct Piece {
    /// Into the vertices of the mesh.
    indices: Vec<u32>,
    center: Vec3,
    radius: f32,
    is_large: bool,
}

impl Piece {
    fn new(mesh: &Mesh, indices: Vec<u32>) -> Self {
        let places = || indices.iter().map(|&number| place(mesh, number));
        let center = places().sum::<Vec3>() / indices.len() as f32;
        Self {
            radius: places().map(|p| p.distance(center)).fold(0.0, f32::max),
            center,
            indices,
            is_large: false,
        }
    }

    /// Its vertices, and its indices into those.
    fn own_vertices(&self) -> (Vec<u32>, Vec<u32>) {
        let mut numbers = self.indices.clone();
        numbers.sort_unstable();
        numbers.dedup();
        let find = |number| numbers.binary_search(number).expect("it is one of them") as u32;
        let indices = self.indices.iter().map(find).collect();
        (numbers, indices)
    }

    /// Half as many triangles, or as few as `most_error` allows, and how far off they are.
    fn simpler(&self, mesh: &Mesh, most_error: f32) -> (Self, f32) {
        let (numbers, indices) = self.own_vertices();
        let points: Vec<[f32; 3]> = (numbers.iter())
            .map(|&number| mesh.vertices[number as usize].position)
            .collect();
        let plain = meshopt::SimplifyOptions::None;
        let Some((new, error)) = half(&indices, &points, most_error, plain) else {
            return (self.clone(), 0.0);
        };
        let simpler = Self {
            indices: new.iter().map(|&i| numbers[i as usize]).collect(),
            ..*self
        };
        (simpler, error)
    }

    fn area(&self, mesh: &Mesh) -> f32 {
        let triangles = self.indices.as_chunks::<3>().0.iter();
        triangles
            .map(|triangle| area(triangle.map(|number| place(mesh, number))))
            .sum()
    }

    /// Adds larger copies of its vertices to the mesh.
    fn grow(&mut self, mesh: &mut Mesh, growth: f32) {
        let (numbers, indices) = self.own_vertices();
        let first = mesh.vertices.len() as u32;
        for number in numbers {
            let old = mesh.vertices[number as usize];
            let position = self.center + (Vec3::from(old.position) - self.center) * growth;
            mesh.vertices.push(Vertex {
                position: position.to_array(),
                ..old
            });
            if let Some(&uv) = mesh.uvs.get(number as usize) {
                mesh.uvs.push(uv);
            }
        }
        self.indices = indices.iter().map(|index| first + index).collect();
        self.radius *= growth;
    }
}

fn place(mesh: &Mesh, number: u32) -> Vec3 {
    mesh.vertices[number as usize].position.into()
}

/// The area of a triangle.
pub fn area([a, b, c]: [Vec3; 3]) -> f32 {
    (b - a).cross(c - a).length() / 2.0
}

/// Half as many triangles, or as few as `most_error` allows, and how far off they are. `None` if it can't
/// get simpler.
pub fn half(
    indices: &[u32],
    points: &[[f32; 3]],
    most_error: f32,
    options: meshopt::SimplifyOptions,
) -> Option<(Vec<u32>, f32)> {
    let bytes = bytemuck::cast_slice(points);
    let adapter = meshopt::VertexDataAdapter::new(bytes, size_of::<[f32; 3]>(), 0)
        .expect("a point is a position");
    let mut error = 0.0;
    let new = meshopt::simplify(
        indices,
        &adapter,
        (indices.len() / 6 * 3).max(3),
        most_error,
        options | meshopt::SimplifyOptions::ErrorAbsolute,
        Some(&mut error),
    );
    (!new.is_empty() && new.len() < indices.len()).then_some((new, error))
}

/// The triangles of each loose piece, if the mesh is made of many small ones.
pub fn loose_pieces(mesh: &Mesh) -> Option<Vec<Vec<u32>>> {
    let pieces = pieces(mesh);
    let are_small = mesh.indices.len() / 3 <= pieces.len() * LARGEST_AVERAGE;
    (pieces.len() >= FEWEST_PIECES && are_small).then_some(pieces)
}

/// The triangles of each piece that is not connected to any other.
fn pieces(mesh: &Mesh) -> Vec<Vec<u32>> {
    // The first vertex at each place, and then the first of everything it is connected to.
    let mut places = HashMap::new();
    let mut first: Vec<u32> = (0u32..)
        .zip(&mesh.vertices)
        .map(|(number, vertex)| {
            // 0 and -0 are the same place, but not the same bits.
            let place = vertex.position.map(|x| (x + 0.0).to_bits());
            *places.entry(place).or_insert(number)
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
    for triangle in triangles {
        let roots = triangle.map(|number| root(&mut first, number));
        let least = roots.into_iter().fold(u32::MAX, u32::min);
        for number in roots {
            first[number as usize] = least;
        }
    }
    let mut known = HashMap::new();
    let mut pieces: Vec<Vec<u32>> = Vec::new();
    for triangle in triangles {
        let next = pieces.len();
        let index = *known.entry(root(&mut first, triangle[0])).or_insert(next);
        if index == next {
            pieces.push(Vec::new());
        }
        pieces[index].extend(triangle);
    }
    pieces
}

/// Sorts pieces along a Z-order curve, so that neighbours in the list are close to each other.
pub fn sort<T>(pieces: Vec<T>, center: impl Fn(&T) -> Vec3) -> Vec<T> {
    let centers: Vec<[f32; 3]> = pieces
        .iter()
        .map(|piece| center(piece).to_array())
        .collect();
    let bytes = bytemuck::cast_slice(&centers);
    let adapter = meshopt::VertexDataAdapter::new(bytes, size_of::<[f32; 3]>(), 0)
        .expect("a center is a position");
    let order = meshopt::spatial_sort_remap(&adapter);
    let mut sorted: Vec<_> = order.into_iter().zip(pieces).collect();
    sorted.sort_by_key(|(order, _)| *order);
    sorted.into_iter().map(|(_, piece)| piece).collect()
}

/// Simplifies each piece on all cores, because a detailed plant has a lot of them. Also gives the
/// largest error.
fn simplify_each(mesh: &Mesh, pieces: &[Piece], most_error: f32) -> (Vec<Piece>, f32) {
    let cores = thread::available_parallelism().map_or(1, usize::from);
    let work = |pieces: &[Piece]| -> Vec<_> {
        let simpler = pieces.iter().map(|piece| piece.simpler(mesh, most_error));
        simpler.collect()
    };
    let results: Vec<(Piece, f32)> = thread::scope(|scope| {
        let threads: Vec<_> = pieces
            .chunks(pieces.len().div_ceil(cores).max(1))
            .map(|part| scope.spawn(move || work(part)))
            .collect();
        let done = threads.into_iter().map(|thread| thread.join());
        done.flat_map(|part| part.expect("simplifying doesn't stop"))
            .collect()
    });
    let error = results.iter().map(|(_, error)| *error).fold(0.0, f32::max);
    let pieces = results.into_iter().map(|(piece, _)| piece).collect();
    (pieces, error)
}

/// Leaves out every second small piece.
fn thin_out(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut small = 0;
    let keep = |piece: &Piece| {
        small += usize::from(!piece.is_large);
        piece.is_large || small % 2 == 1
    };
    pieces.into_iter().filter(keep).collect()
}

fn small(pieces: &[Piece]) -> impl Iterator<Item = &Piece> + Clone {
    pieces.iter().filter(|piece| !piece.is_large)
}

fn small_area(mesh: &Mesh, pieces: &[Piece]) -> f32 {
    small(pieces).map(|piece| piece.area(mesh)).sum()
}

fn average_radius<'a>(pieces: impl Iterator<Item = &'a Piece> + Clone) -> f32 {
    let count = pieces.clone().count().max(1);
    pieces.map(|piece| piece.radius).sum::<f32>() / count as f32
}

/// Adds simpler versions, each with about half the triangles of the one before it. Does nothing and
/// returns false if the mesh isn't made of many small pieces.
pub fn add_lods(mesh: &mut Mesh) -> bool {
    let Some(loose) = loose_pieces(mesh) else {
        return false;
    };
    let mut pieces: Vec<_> = (loose.into_iter())
        .map(|indices| Piece::new(mesh, indices))
        .collect();
    pieces = sort(pieces, |piece| piece.center);
    let large = average_radius(pieces.iter()) * LARGE;
    for piece in &mut pieces {
        piece.is_large = piece.radius > large;
    }
    let full_area = small_area(mesh, &pieces);
    let mut known = 0.0;
    let mut before = mesh.indices.len() / 3;
    while gets_simpler(mesh.lods.len(), before) {
        let count = |pieces: &[Piece]| pieces.iter().map(|p| p.indices.len() / 3).sum::<usize>();
        let radius = average_radius(small(&pieces));
        let thinning = f32::max(known, radius * SQRT_2 * THINNING_ERROR);
        let (simpler, error) = simplify_each(mesh, &pieces, thinning - known);
        if count(&simpler) * 10 <= before * 7 {
            pieces = simpler;
            known += error;
        } else {
            pieces = thin_out(pieces);
            known = thinning;
        }
        let now = count(&pieces);
        // Some plants can't get much simpler.
        if now * 4 > before * 3 {
            break;
        }
        before = now;
        // Larger pieces cover as much as before.
        let growth = (full_area / small_area(mesh, &pieces).max(1e-12)).sqrt();
        if growth > LEAST_GROWTH {
            for piece in pieces.iter_mut().filter(|piece| !piece.is_large) {
                piece.grow(mesh, growth.min(MOST_GROWTH));
            }
        }
        let indices = pieces.iter().flat_map(|piece| &piece.indices).copied();
        mesh.lods.push(Lod {
            indices: indices.collect(),
            error: known,
        });
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{mesh, random::Random};

    /// A crown of loose leaves, the way a model from a file is.
    fn crown() -> Mesh {
        let (_, crown) = mesh::tree(&mut Random::new(1), 3000);
        let points = (crown.vertices.iter()).map(|v| (v.position.into(), v.normal.into()));
        let uvs = vec![[0.5; 2]; crown.vertices.len()];
        let mut mesh = Mesh::new(points, crown.indices, Some(uvs));
        mesh.cutout = true;
        mesh
    }

    #[test]
    fn plants_cover_as_much_with_fewer_triangles() {
        let mesh = crown().with_lods();
        assert_eq!(mesh.lods.len(), 5);
        assert_eq!(mesh.uvs.len(), mesh.vertices.len());
        let area = |indices: &[u32]| Piece::new(&mesh, indices.to_vec()).area(&mesh);
        let mut previous = (mesh.indices.len(), 0.0);
        for lod in &mesh.lods {
            assert!(lod.indices.len() * 4 <= previous.0 * 3 && lod.error >= previous.1);
            let share = area(&lod.indices) / area(&mesh.indices);
            assert!((0.8..1.25).contains(&share), "{share}");
            previous = (lod.indices.len(), lod.error);
        }
    }

    #[test]
    fn simpler_versions_do_not_change_the_size() {
        let plain = crown();
        let (corners, count) = (plain.corners(), plain.vertices.len());
        let mesh = plain.with_lods();
        assert!(mesh.vertices.len() > count);
        assert_eq!(mesh.corners(), corners);
        assert_eq!(mesh.own_vertices().len(), count);
        assert_eq!(mesh.without_lods().vertices.len(), count);
    }

    #[test]
    fn large_pieces_stay() {
        let mut mesh = crown();
        let first = mesh.vertices.len() as u32;
        let branch = [Vec3::ZERO, Vec3::Y * 5.0, Vec3::new(0.2, 5.0, 0.0)];
        mesh.vertices.extend(branch.map(|p| Vertex {
            position: p.to_array(),
            normal: [0.0, 0.0, 1.0],
        }));
        mesh.uvs.extend([[0.0; 2]; 3]);
        mesh.indices.extend([first, first + 1, first + 2]);
        let mesh = mesh.with_lods();
        assert_eq!(mesh.lods.len(), 5);
        assert!(mesh.lods.iter().all(|lod| lod.indices.contains(&first)));
    }

    #[test]
    fn a_zero_with_a_minus_is_the_same_place() {
        let points = [
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [-0.0, 0.0, -0.0],
            [-1.0, 0.0, 0.0],
            [-0.0, 1.0, 0.0],
        ];
        let points = points.map(|point| (Vec3::from(point), Vec3::Z));
        let mesh = Mesh::new(points, (0..6).collect(), None);
        assert_eq!(pieces(&mesh), [[0, 1, 2, 3, 4, 5]]);
    }

    #[test]
    fn a_surface_is_not_a_plant() {
        let mut ball = mesh::sphere(24);
        assert!(!add_lods(&mut ball));
        ball.cutout = true;
        assert!(ball.with_lods().lods.is_empty());
    }

    #[test]
    fn a_detailed_plant_gets_more_simple_versions() {
        let (_, crown) = mesh::tree(&mut Random::new(1), 200_000);
        let points = (crown.vertices.iter()).map(|v| (v.position.into(), v.normal.into()));
        let mut mesh = Mesh::new(points, crown.indices, None);
        mesh.cutout = true;
        let mesh = mesh.with_lods();
        let last = mesh.lods.last().unwrap().indices.len() / 3;
        assert!(mesh.lods.len() > 5 && last < 4000, "{last}");
    }
}
