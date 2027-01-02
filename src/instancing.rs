//! Hierarchical instancing: keeps a branch or a twig that a mesh repeats many times only once.
//!
//! A detailed tree is usually made of a few twigs that were placed hundreds of times, turned and
//! resized, and then written to its file as one large mesh. Here those twigs are found again, by going
//! through the triangles in the order of the file: a copy uses the same places on the images in the
//! same order, and is a turned, moved and resized version of the first one.

use std::{collections::HashMap, thread};

use glam::{DMat3, DVec3, Mat4, Vec3};

use crate::mesh::{Lod, Mesh};

/// Smaller meshes aren't worth it, in triangles.
const FEWEST_TRIANGLES: usize = 20_000;
/// A repeated part has at least this many triangles.
const SMALLEST_PART: usize = 200;
/// And at most this many, which limits how long the search takes.
const LARGEST_PART: usize = 20_000;
/// The parts together have to be this many times smaller than the mesh.
const LEAST_GAIN: usize = 4;
/// The full mesh only keeps versions with this many times fewer triangles.
const WHOLE_FROM: usize = 16;
/// How many triangles are compared to start with.
const START: usize = 64;
/// How many later places with the same triangle are compared with a new part.
const PLACES: usize = 12;
/// How far a copy can be from its original, in sizes of it.
const TOLERANCE: f64 = 1e-3;
/// How many times more triangles than the mesh has are compared before the search gives up.
const PATIENCE: usize = 60;

/// A part of a mesh, and everywhere the mesh has it.
pub struct Part {
    /// With its own simpler versions.
    pub mesh: Mesh,
    /// Only turned, moved and resized.
    pub places: Vec<Mat4>,
}

/// A mesh that is made of copies.
pub struct Repeats {
    pub parts: Vec<Part>,
    /// How far each version that is drawn from the parts is from the full mesh. Parts with fewer
    /// versions use their last one.
    pub errors: Vec<f32>,
    /// The simpler versions after those, as in any other mesh, with only the vertices that they need.
    pub far: Mesh,
}

/// The same triangles, as `first` and how many.
#[derive(Clone, Copy)]
struct Known {
    first: usize,
    length: usize,
}

/// Turns, resizes and moves.
#[derive(Clone, Copy)]
struct Fit {
    turn: DMat3,
    shift: DVec3,
    scale: f64,
}

impl Fit {
    /// What takes points to others, if something does that only turns, resizes and moves.
    fn new(pairs: impl Iterator<Item = [DVec3; 2]> + Clone) -> Option<Self> {
        let count = pairs.clone().count().max(1) as f64;
        let [from, to] = (pairs.clone())
            .fold([DVec3::ZERO; 2], |[a, b], [x, y]| [a + x, b + y])
            .map(|sum| sum / count);
        let outer = |a: DVec3, b: DVec3| DMat3::from_cols(a * b.x, a * b.y, a * b.z);
        let (mut own, mut both) = (DMat3::ZERO, DMat3::ZERO);
        for [a, b] in pairs {
            own += outer(a - from, a - from);
            both += outer(b - to, a - from);
        }
        // Flat parts would need something else. The needles of a twig never are.
        let size = own.x_axis.x + own.y_axis.y + own.z_axis.z;
        if own.determinant() <= size.powi(3) * 1e-9 {
            return None;
        }
        let turn = both * own.inverse();
        let scale = turn.determinant().cbrt();
        if scale.is_nan() || scale <= 1e-3 {
            return None;
        }
        let square = turn.transpose() * turn * (1.0 / (scale * scale));
        let is_turned = (square - DMat3::IDENTITY)
            .to_cols_array()
            .iter()
            .all(|off| off.abs() < 0.01);
        is_turned.then_some(Self {
            turn,
            shift: to - turn * from,
            scale,
        })
    }

    fn matrix(&self) -> Mat4 {
        let [x, y, z] = [self.turn.x_axis, self.turn.y_axis, self.turn.z_axis];
        Mat4::from_cols(
            x.as_vec3().extend(0.0),
            y.as_vec3().extend(0.0),
            z.as_vec3().extend(0.0),
            self.shift.as_vec3().extend(1.0),
        )
    }
}

struct Search<'a> {
    mesh: &'a Mesh,
    triangles: &'a [[u32; 3]],
    /// Triangles with the same places on the images have the same number.
    looks: Vec<u32>,
    compared: usize,
}

impl Search<'_> {
    fn corner(&self, number: usize) -> DVec3 {
        let index = self.triangles[number / 3][number % 3];
        Vec3::from(self.mesh.vertices[index as usize].position).as_dvec3()
    }

    /// What takes `length` triangles at `first` to those at `second`.
    fn fit(&self, first: usize, second: usize, length: usize) -> Option<Fit> {
        // A few hundred corners are as good as all.
        let step = (length * 3 / 400).max(1);
        let corners = (0..length * 3).step_by(step);
        Fit::new(corners.map(|i| [first * 3 + i, second * 3 + i].map(|at| self.corner(at))))
    }

    /// The first of the triangles that isn't where it should be.
    fn first_off(&self, known: Known, second: usize, fit: &Fit, tolerance: f64) -> Option<usize> {
        let most = tolerance * self.size(known) * fit.scale;
        (0..known.length * 3)
            .find(|i| {
                let [a, b] = [known.first, second].map(|at| at * 3 + i);
                let off = fit.turn * self.corner(a) + fit.shift - self.corner(b);
                if off.abs().max_element() > most {
                    return true;
                }
                // It also has to face the same way, or light would fall on it differently.
                let [a, b] = [a, b].map(|at| {
                    let index = self.triangles[at / 3][at % 3];
                    Vec3::from(self.mesh.vertices[index as usize].normal).as_dvec3()
                });
                (fit.turn * a / fit.scale - b).abs().max_element() > 0.1
            })
            .map(|corner| corner / 3)
    }

    /// How large some triangles are.
    fn size(&self, known: Known) -> f64 {
        let start = [DVec3::INFINITY, DVec3::NEG_INFINITY];
        let corners = known.first * 3..(known.first + known.length) * 3;
        let [low, high] = corners.step_by(5).fold(start, |[low, high], at| {
            let corner = self.corner(at);
            [low.min(corner), high.max(corner)]
        });
        (high - low).max_element()
    }

    /// Where `known` is at `second`, if it is there.
    fn place(&mut self, known: Known, second: usize) -> Option<Fit> {
        let Known { first, length } = known;
        let same = self.looks.get(second..second + length)? == &self.looks[first..first + length];
        if !same {
            return None;
        }
        self.compared += length;
        let fit = self.fit(first, second, length)?;
        let is_off = self.first_off(known, second, &fit, TOLERANCE).is_some();
        (!is_off).then_some(fit)
    }

    /// How many triangles from `first` on are copied at `second`.
    fn common(&mut self, first: usize, second: usize) -> usize {
        let most = (second - first)
            .min(self.looks.len() - second)
            .min(LARGEST_PART);
        let same = |i: &usize| self.looks[first + i] == self.looks[second + i];
        let most = (0..most).take_while(same).count();
        self.compared += most.min(START);
        if most < START {
            return 0;
        }
        // What fits a few triangles isn't exact enough for all, so it gets better step by step.
        let mut sure = START;
        loop {
            self.compared += sure;
            let Some(fit) = self.fit(first, second, sure) else {
                return 0;
            };
            let length = sure;
            if (self.first_off(Known { first, length }, second, &fit, TOLERANCE)).is_some() {
                return if sure == START { 0 } else { sure / 2 };
            }
            if sure == most {
                return most;
            }
            let length = (sure * 2).min(most);
            let known = Known { first, length };
            match self.first_off(known, second, &fit, TOLERANCE * 10.0) {
                Some(off) if off <= sure + sure / 8 => return off,
                Some(off) => sure = off,
                None => sure = length,
            }
        }
    }
}

/// The number of each triangle's look.
fn looks(mesh: &Mesh, triangles: &[[u32; 3]]) -> Vec<u32> {
    let mut known = HashMap::new();
    (triangles.iter())
        .map(|triangle| {
            let places = triangle.map(|index| mesh.uvs[index as usize].map(f32::to_bits));
            let next = known.len() as u32;
            *known.entry(places).or_insert(next)
        })
        .collect()
}

/// The repeated parts of a mesh with where they are, and the triangles that are in none.
type Found = (Vec<(Known, Vec<Mat4>)>, Vec<usize>);

fn search(mesh: &Mesh) -> Option<Found> {
    let triangles = mesh.indices.as_chunks::<3>().0;
    let count = triangles.len();
    let mut search = Search {
        mesh,
        triangles,
        looks: looks(mesh, triangles),
        compared: 0,
    };
    let looks = search.looks.iter().max().map_or(0, |last| last + 1) as usize;
    // For each look, where it comes next.
    let mut next = vec![usize::MAX; count];
    let mut last = vec![usize::MAX; looks];
    for (at, &look) in search.looks.iter().enumerate().rev() {
        next[at] = last[look as usize];
        last[look as usize] = at;
    }
    let mut parts: Vec<(Known, Vec<Mat4>)> = Vec::new();
    let mut starts: HashMap<u32, Vec<usize>> = HashMap::new();
    let mut loose = Vec::new();
    let mut at = 0;
    while at < count {
        if search.compared > count * PATIENCE || loose.len() * LEAST_GAIN > count {
            return None;
        }
        let look = search.looks[at];
        let found = starts.get(&look).into_iter().flatten().find_map(|&part| {
            let fit = search.place(parts[part].0, at)?;
            Some((part, fit))
        });
        if let Some((part, fit)) = found {
            parts[part].1.push(fit.matrix());
            at += parts[part].0.length;
            continue;
        }
        let mut lengths = Vec::new();
        let mut other = next[at];
        for _ in 0..PLACES {
            if other == usize::MAX {
                break;
            }
            lengths.push(search.common(at, other));
            other = next[other];
        }
        lengths.retain(|length| *length >= SMALLEST_PART);
        lengths.sort_unstable();
        // Two copies beside each other are alike for longer than the part itself.
        let Some(&length) = lengths.get(lengths.len() / 2) else {
            loose.push(at);
            at += 1;
            continue;
        };
        let known = Known { first: at, length };
        starts.entry(look).or_default().push(parts.len());
        parts.push((known, vec![Mat4::IDENTITY]));
        at += length;
    }
    Some((parts, loose))
}

/// Some triangles of a mesh, with only the vertices that they need.
fn taken_out(mesh: &Mesh, lists: &[&[u32]]) -> (Mesh, Vec<Vec<u32>>) {
    let mut known = HashMap::new();
    let mut new = Mesh::default();
    (new.two_sided, new.cutout, new.tiled) = (mesh.two_sided, mesh.cutout, mesh.tiled);
    let lists = lists.iter().map(|indices| {
        let indices = indices.iter().map(|&index| {
            *known.entry(index).or_insert_with(|| {
                new.vertices.push(mesh.vertices[index as usize]);
                new.uvs.push(mesh.uvs[index as usize]);
                new.vertices.len() as u32 - 1
            })
        });
        indices.collect()
    });
    let lists = lists.collect();
    (new, lists)
}

fn scale(place: &Mat4) -> f32 {
    place.x_axis.truncate().length()
}

impl Repeats {
    /// `None` if the mesh doesn't repeat enough.
    pub fn find(mesh: &Mesh) -> Option<Self> {
        let count = mesh.indices.len() / 3;
        if count < FEWEST_TRIANGLES || mesh.uvs.len() != mesh.vertices.len() {
            return None;
        }
        if !mesh.skin.is_empty() || mesh.keeps_edge {
            return None;
        }
        // Without a much simpler version, there would be nothing to send rays at.
        let far = (mesh.lods.iter())
            .position(|lod| lod.indices.len() * WHOLE_FROM <= mesh.indices.len())?;
        let (found, loose) = search(mesh)?;
        let stored: usize = found.iter().map(|(known, _)| known.length).sum();
        if (stored + loose.len()) * LEAST_GAIN > count {
            return None;
        }
        let triangles = mesh.indices.as_chunks::<3>().0;
        let whole = |indices: &[u32]| {
            let (mut part, mut lists) = taken_out(mesh, &[indices]);
            part.indices = lists.remove(0);
            part.with_lods()
        };
        let mut parts: Vec<Part> = (found.into_iter())
            .map(|(Known { first, length }, places)| Part {
                mesh: whole(&mesh.indices[first * 3..(first + length) * 3]),
                places,
            })
            .collect();
        if !loose.is_empty() {
            let indices: Vec<u32> = (loose.iter()).flat_map(|&at| triangles[at]).collect();
            parts.push(Part {
                mesh: whole(&indices),
                places: vec![Mat4::IDENTITY],
            });
        }

        // Versions made of parts, until the first one of the full mesh is as good.
        let error = |level: usize| {
            let errors = parts.iter().map(|part| {
                let largest = part.places.iter().map(scale).fold(0.0, f32::max);
                let known = part.mesh.lods[..level.min(part.mesh.lods.len())].last();
                known.map_or(0.0, |lod| lod.error) * largest
            });
            errors.fold(0.0, f32::max)
        };
        let mut errors = vec![0.0];
        for level in 1..=far {
            let next = error(level);
            if next <= errors[level - 1] || next >= mesh.lods[far].error {
                break;
            }
            errors.push(next);
        }

        let kept = &mesh.lods[far..];
        let lists: Vec<&[u32]> = kept.iter().map(|lod| &lod.indices[..]).collect();
        let (mut simple, lists) = taken_out(mesh, &lists);
        simple.lods = (lists.into_iter().zip(kept))
            .map(|(indices, lod)| Lod {
                indices,
                error: lod.error,
            })
            .collect();
        Some(Self {
            parts,
            errors,
            far: simple,
        })
    }

    /// Looks for them in many meshes at once.
    pub fn find_all<'a>(meshes: impl IntoIterator<Item = &'a Mesh>) -> Vec<Option<Self>> {
        thread::scope(|scope| {
            let threads: Vec<_> = (meshes.into_iter())
                .map(|mesh| {
                    // Most are small, and not worth a thread.
                    let is_large = mesh.indices.len() / 3 >= FEWEST_TRIANGLES;
                    is_large.then(|| scope.spawn(|| Self::find(mesh)))
                })
                .collect();
            let done = threads.into_iter().map(|thread| {
                thread.and_then(|thread| thread.join().expect("the search doesn't stop"))
            });
            done.collect()
        })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{mesh, mesh::Vertex, random::Random};
    use glam::Quat;

    /// A crown of a few twigs, each placed many times, as one mesh.
    pub fn repeating_crown(twigs: usize, copies: usize) -> Mesh {
        let random = &mut Random::new(7);
        let twigs: Vec<Mesh> = (0..twigs)
            .map(|_| {
                let (_, mut twig) = mesh::tree(random, 300);
                let leaves = (0..twig.vertices.len()).map(|i| [i as f32 * 0.001, 0.5]);
                twig.uvs = leaves.collect();
                twig
            })
            .collect();
        let mut crown = Mesh::default();
        (crown.cutout, crown.two_sided) = (true, true);
        for copy in 0..copies {
            let twig = &twigs[copy * 7 % twigs.len()];
            let mut side = || random.between(-1.0, 1.0);
            let turn = Quat::from_xyzw(side(), side(), side(), side()).normalize();
            let place = Vec3::new(side(), side() + 1.5, side()) * 2.0;
            let size = 0.15 + 0.05 * side();
            let first = crown.vertices.len() as u32;
            crown
                .vertices
                .extend(twig.vertices.iter().map(|vertex| Vertex {
                    position: (place + turn * Vec3::from(vertex.position) * size).to_array(),
                    normal: (turn * Vec3::from(vertex.normal)).to_array(),
                }));
            crown.uvs.extend(&twig.uvs);
            (crown.indices).extend(twig.indices.iter().map(|index| first + index));
        }
        crown
    }

    /// The corners of all triangles, as the parts make them.
    fn corners(repeats: &Repeats) -> usize {
        let parts = repeats.parts.iter();
        parts
            .map(|part| part.mesh.indices.len() * part.places.len())
            .sum()
    }

    #[test]
    fn twigs_are_found_and_kept_once() {
        let crown = repeating_crown(3, 120).with_lods();
        let repeats = Repeats::find(&crown).unwrap();
        assert_eq!(corners(&repeats), crown.indices.len());
        let places: usize = repeats.parts.iter().map(|part| part.places.len()).sum();
        assert_eq!((repeats.parts.len(), places), (3, 120));
        // Every corner is where it was.
        let mut made: Vec<Vec3> = Vec::new();
        for part in &repeats.parts {
            for place in &part.places {
                let corner = |&index: &u32| part.mesh.vertices[index as usize].position.into();
                made.extend((part.mesh.indices.iter()).map(|i| place.transform_point3(corner(i))));
            }
        }
        let mut real: Vec<Vec3> = (crown.indices.iter())
            .map(|&index| crown.vertices[index as usize].position.into())
            .collect();
        for corners in [&mut made, &mut real] {
            corners.sort_by(|a, b| a.x.total_cmp(&b.x));
        }
        assert!((made.iter().zip(&real)).all(|(a, b)| (a.x - b.x).abs() < 1e-3));
        // Simpler versions get worse, and those of the full mesh go on from there.
        let last = *repeats.errors.last().unwrap();
        assert!(repeats.errors.is_sorted() && last < repeats.far.lods[0].error);
        assert!(repeats.far.lods[0].indices.len() * WHOLE_FROM <= crown.indices.len());
        assert!(repeats.far.vertices.len() * 4 < crown.vertices.len());
    }

    #[test]
    fn what_is_in_no_twig_stays() {
        let mut crown = repeating_crown(2, 100);
        let (_, other) = mesh::tree(&mut Random::new(99), 500);
        let first = crown.vertices.len() as u32;
        crown
            .uvs
            .extend((0..other.vertices.len()).map(|i| [i as f32, 9.0]));
        crown.vertices.extend(&other.vertices);
        crown
            .indices
            .extend(other.indices.iter().map(|i| first + i));
        let crown = crown.with_lods();
        let repeats = Repeats::find(&crown).unwrap();
        assert_eq!(repeats.parts.len(), 3);
        assert_eq!(corners(&repeats), crown.indices.len());
    }

    #[test]
    fn what_does_not_repeat_is_left_alone() {
        let (_, crown) = mesh::tree(&mut Random::new(1), 30_000);
        let points = (crown.vertices.iter()).map(|v| (v.position.into(), v.normal.into()));
        // All leaves look the same, but none of their groups do.
        let uvs = (0..crown.vertices.len()).map(|i| [(i % 4) as f32, 0.0]);
        let mut mesh = Mesh::new(points, crown.indices, Some(uvs.collect()));
        mesh.cutout = true;
        assert!(Repeats::find(&mesh.with_lods()).is_none());
        assert!(Repeats::find(&repeating_crown(2, 4).with_lods()).is_none());
    }

    #[test]
    #[ignore = "needs a model in MODEL"]
    fn a_model_from_a_file() {
        let path = std::env::var("MODEL").unwrap();
        let model = crate::model::Model::open(std::path::Path::new(&path), None).unwrap();
        for (mesh, _) in model.pieces.into_iter().flat_map(|piece| piece.parts) {
            let mesh = &mesh.with_lods();
            let start = std::time::Instant::now();
            let found = Repeats::find(mesh);
            let time = start.elapsed();
            let before = mesh.bytes();
            let triangles = mesh.indices.len() / 3;
            let Some(found) = found else {
                println!("{} {triangles}: nothing, {time:?}", mesh.name);
                continue;
            };
            let after = (found.parts.iter().map(|part| part.mesh.bytes()))
                .fold(found.far.bytes(), |[a, b], [c, d]| [a + c, b + d]);
            let lods = mesh
                .lods
                .iter()
                .map(|lod| (lod.indices.len() / 3, lod.error));
            println!(
                "{} {triangles}: {} parts, {} copies, {time:?}, {before:?} to {after:?}",
                mesh.name,
                found.parts.len(),
                found
                    .parts
                    .iter()
                    .map(|part| part.places.len())
                    .sum::<usize>(),
            );
            println!("  {:?}\n  {:?}", lods.collect::<Vec<_>>(), found.errors);
            for part in &found.parts {
                let lods = part
                    .mesh
                    .lods
                    .iter()
                    .map(|lod| (lod.indices.len() / 3, lod.error));
                println!(
                    "  {} {:?}",
                    part.mesh.indices.len() / 3,
                    lods.collect::<Vec<_>>()
                );
            }
        }
    }
}
