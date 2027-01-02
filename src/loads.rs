//! How much every bond of a building carries, and which ones can't any more.
//!
//! Pieces are stiff and the bonds between them are springs, so what each one carries follows from how far all
//! pieces give way until nothing falls. That is a large set of equations, solved with conjugate gradients. Alone
//! they need hundreds of rounds for a building with a hole, so groups of pieces are solved first and exactly,
//! which takes the slow part away. See destruction.rs for what happens to what breaks.

use std::{collections::HashMap, sync::Arc};

use faer::{
    Mat, Side,
    linalg::solvers::Solve,
    sparse::{SparseColMat, Triplet, linalg::solvers::Llt},
};
use glam::Vec3;

use crate::fracture::{Breaks, Patch};

type V3 = [f64; 3];
/// Three numbers for moving, and three for turning.
type V6 = [f64; 6];
type M6 = [V6; 6];

const GRAVITY: f64 = 9.81;
/// How large the cubes are that make one group, in meters.
const GROUP: f64 = 2.6;
/// Two pieces that only touch in so many square meters don't move as one.
const SMALL: f64 = 0.02;
/// The most rounds for one answer. What isn't good enough then counts all the same.
const MOST_ROUNDS: usize = 300;
/// What is left of the forces, squared, when an answer is good enough.
const GOOD: f64 = 1e-4;
/// A support that goes away suddenly lets the rest swing past its new place, so what a bond gained counts more.
const SWING: f64 = 0.8;
/// How much of its strength each bond needs at most while nothing is broken. Buildings are made by eye, and
/// one that falls down by itself is no use to anyone.
const AT_REST: f64 = 0.45;

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn added(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn times(matrix: &[V3; 3], vector: V3) -> V3 {
    matrix.map(|row| dot(row, vector))
}

fn halves(x: &V6) -> (V3, V3) {
    ([x[0], x[1], x[2]], [x[3], x[4], x[5]])
}

fn double(vector: Vec3) -> V3 {
    vector.as_dvec3().to_array()
}

/// What two pieces hold each other with, or a piece and the ground.
#[derive(Clone)]
pub struct Bond {
    pub a: u32,
    /// Nothing if it is the ground.
    pub b: Option<u32>,
    pub area: f32,
    pub middle: Vec3,
    /// There are steel bars in it.
    pub steel: bool,
    /// The energy that breaks it, in joules.
    pub tough: f32,
    normal: V3,
    spread: [V3; 3],
    /// How much it resists being stretched, and being bent.
    stretch: f64,
    bend: [V3; 3],
    /// The stress in pascals that it takes: pulled, pushed sideways and pressed.
    limits: V3,
    /// From the middle of each piece.
    arms: [V3; 2],
}

impl Bond {
    /// `strength` counts for how it breaks, and not for how much it gives way.
    pub fn new(
        [a, b]: [(u32, Vec3, Breaks); 2],
        is_ground: bool,
        patch: &Patch,
        strength: f32,
        steel: bool,
    ) -> Self {
        let traits = [a.2, b.2].map(|breaks| breaks.substance.traits());
        let weaker = |of: fn(&crate::fracture::Traits) -> f64| {
            let [one, other] = [0, 1].map(|side| {
                let own = f64::from([a.2, b.2][side].strength);
                of(&traits[side]) * own
            });
            one.min(other) * f64::from(strength)
        };
        let middle = patch.middle;
        let arms = [a.1, b.1].map(|center| double(middle - center));
        let long = if is_ground {
            2.0 * (middle - a.1).length()
        } else {
            (b.1 - a.1).length()
        };
        let stiff = traits[0].stiff.min(traits[1].stiff) / f64::from(long).max(0.15);
        let spread = patch.spread.transpose().to_cols_array_2d();
        let spread = spread.map(|row| row.map(f64::from));
        let sum = spread[0][0] + spread[1][1] + spread[2][2];
        let mut bend = [[0.0; 3]; 3];
        for (i, row) in bend.iter_mut().enumerate() {
            for (j, value) in row.iter_mut().enumerate() {
                let own = if i == j { sum + 1e-6 } else { 0.0 };
                *value = stiff * (own - spread[i][j]);
            }
        }
        let tough = [0, 1].map(|side| traits[side].tough * [a.2, b.2][side].strength);
        Self {
            a: a.0,
            b: (!is_ground).then_some(b.0),
            area: patch.area,
            middle,
            steel,
            tough: tough[0].min(tough[1]) * strength * patch.area * if steel { 2.2 } else { 1.0 },
            normal: double(patch.normal),
            spread,
            stretch: stiff * f64::from(patch.area),
            bend,
            limits: [
                weaker(|traits| traits.pull),
                weaker(|traits| traits.shear),
                weaker(|traits| traits.press),
            ],
            arms,
        }
    }

    /// The force and the turning that go through it when the pieces give way like this.
    fn carries(&self, x: &[V6]) -> (V3, V3) {
        let (moved, turned) = halves(&x[self.a as usize]);
        let own = added(moved, cross(turned, self.arms[0]));
        let (other, other_turned) = match self.b {
            Some(b) => {
                let (moved, turned) = halves(&x[b as usize]);
                (added(moved, cross(turned, self.arms[1])), turned)
            }
            None => ([0.0; 3], [0.0; 3]),
        };
        let force = [0, 1, 2].map(|i| self.stretch * (other[i] - own[i]));
        let turn = [0, 1, 2].map(|i| other_turned[i] - turned[i]);
        (force, times(&self.bend, turn))
    }

    /// How much of its strength it needs. At 1, it breaks.
    fn used(&self, x: &[V6]) -> f64 {
        let (force, turn) = self.carries(x);
        let area = f64::from(self.area);
        let pulled = dot(force, self.normal);
        let side = (dot(force, force) - pulled * pulled).max(0.0).sqrt();
        let twist = dot(turn, self.normal);
        let bend = [0, 1, 2].map(|i| turn[i] - twist * self.normal[i]);
        let size = dot(bend, bend).sqrt();
        // At the edge, as if it was a rectangle.
        let edge = match size > 1e-9 {
            true => {
                let axis = bend.map(|part| part / size);
                let across = cross(self.normal, axis);
                let wide = dot(across, times(&self.spread, across)) / area;
                size * (3.0 * wide).sqrt() / (wide * area).max(1e-9)
            }
            false => 0.0,
        };
        let pull = pulled / area + edge;
        let press = edge - pulled / area;
        let [most_pull, most_side, most_press] = self.limits;
        (pull / most_pull)
            .max(press / most_press)
            .max(side / area / most_side)
    }

    /// What moving and turning the second side by one does to the force and the turning at the first.
    fn block(&self, r: V3, s: V3) -> M6 {
        let skewed = |r: V3| [[0.0, -r[2], r[1]], [r[2], 0.0, -r[0]], [-r[1], r[0], 0.0]];
        let (r, s) = (skewed(r), skewed(s));
        let mut block = [[0.0; 6]; 6];
        for i in 0..3 {
            block[i][i] = self.stretch;
            for j in 0..3 {
                block[i][3 + j] = -self.stretch * s[i][j];
                block[3 + i][j] = self.stretch * r[i][j];
                let both: f64 = (0..3).map(|k| r[i][k] * s[k][j]).sum();
                block[3 + i][3 + j] = self.bend[i][j] - self.stretch * both;
            }
        }
        block
    }
}

fn add(to: &mut M6, block: &M6, sign: f64) {
    for (row, other) in to.iter_mut().zip(block) {
        for (value, other) in row.iter_mut().zip(other) {
            *value += sign * other;
        }
    }
}

/// The matrix that undoes another one.
fn inverse(matrix: &M6) -> M6 {
    let mut rows = [[0.0; 12]; 6];
    for (i, row) in rows.iter_mut().enumerate() {
        row[..6].copy_from_slice(&matrix[i]);
        row[6 + i] = 1.0;
    }
    for column in 0..6 {
        let size = |row: &usize| rows[*row][column].abs();
        let largest = (column..6).max_by(|a, b| size(a).total_cmp(&size(b)));
        rows.swap(column, largest.unwrap_or(column));
        let by = 1.0 / rows[column][column];
        rows[column].iter_mut().for_each(|value| *value *= by);
        let pivot = rows[column];
        for (_, row) in rows
            .iter_mut()
            .enumerate()
            .filter(|(row, _)| *row != column)
        {
            let by = row[column];
            row.iter_mut()
                .zip(pivot)
                .for_each(|(value, pivot)| *value -= by * pivot);
        }
    }
    std::array::from_fn(|i| std::array::from_fn(|j| rows[i][6 + j]))
}

/// Groups of pieces that are close together, which are solved exactly.
struct Groups {
    count: usize,
    /// The group of each piece, and how far its middle is from that of the group.
    of: Vec<u32>,
    arms: Vec<V3>,
    solved: Llt<usize, f64>,
}

/// What is asked about a building.
pub struct Question {
    pub broken: Vec<bool>,
    /// The pieces that the building still holds.
    pub held: Vec<bool>,
    /// Other forces on them, such as what lies on a floor, in newtons.
    pub extra: Vec<Vec3>,
}

pub struct Loads {
    bonds: Arc<Vec<Bond>>,
    middles: Vec<V3>,
    masses: Vec<f64>,
    /// How much stronger each bond is than its substance, so that the building stands at the start.
    firm: Vec<f64>,
    is_settled: bool,
    /// How far every piece gives way, and what that was evened out before.
    x: Vec<V6>,
    before: Vec<V6>,
}

impl Loads {
    pub fn new(pieces: &[(Vec3, f32)], bonds: Arc<Vec<Bond>>) -> Self {
        Self {
            middles: pieces.iter().map(|piece| double(piece.0)).collect(),
            masses: pieces.iter().map(|piece| f64::from(piece.1)).collect(),
            firm: vec![1.0; bonds.len()],
            is_settled: false,
            x: vec![[0.0; 6]; pieces.len()],
            before: vec![[0.0; 6]; pieces.len()],
            bonds,
        }
    }

    /// Returns the bonds that carry too much. The first time, it makes those stronger instead.
    pub fn answer(&mut self, question: &Question) -> Vec<u32> {
        let Question {
            broken,
            held,
            extra,
        } = question;
        let live: Vec<usize> = (0..held.len()).filter(|piece| held[*piece]).collect();
        for piece in (0..held.len()).filter(|piece| !held[*piece]) {
            self.x[piece] = [0.0; 6];
        }
        let all = self.bonds.clone();
        let used = (0..all.len()).filter(|&bond| {
            let own = &all[bond];
            !broken[bond] && held[own.a as usize] && own.b.is_none_or(|b| held[b as usize])
        });
        let used: Vec<usize> = used.collect();
        if live.is_empty() || used.is_empty() {
            return Vec::new();
        }
        self.solve(&live, &used, extra);
        let swing = if self.is_settled { SWING } else { 0.0 };
        let most = self.x.iter().zip(&self.before);
        let most =
            most.map(|(x, before)| std::array::from_fn(|i| x[i] + swing * (x[i] - before[i])));
        let most: Vec<V6> = most.collect();
        if !self.is_settled {
            self.is_settled = true;
            self.before.clone_from(&self.x);
            for bond in used {
                self.firm[bond] = (all[bond].used(&most) / AT_REST).max(1.0);
            }
            return Vec::new();
        }
        for (before, x) in self.before.iter_mut().zip(&self.x) {
            for (before, x) in before.iter_mut().zip(x) {
                *before += 0.5 * (x - *before);
            }
        }
        let parts = used.iter();
        let parts = parts.map(|&bond| (bond as u32, all[bond].used(&most) / self.firm[bond]));
        let parts: Vec<(u32, f64)> = parts.collect();
        let worst = parts.iter().map(|part| part.1).fold(0.0, f64::max);
        // The weakest first, because that changes what the others carry.
        let limit = (worst * 0.6).clamp(1.0, 2.5);
        let over = parts.iter().filter(|part| part.1 > limit);
        over.map(|part| part.0).collect()
    }

    /// Finds out how far everything gives way.
    fn solve(&mut self, live: &[usize], used: &[usize], extra: &[Vec3]) {
        let bonds = self.bonds.clone();
        let count = self.middles.len();
        let mut near = vec![[[0.0; 6]; 6]; count];
        for bond in used.iter().map(|&bond| &bonds[bond]) {
            let [r, s] = bond.arms;
            add(&mut near[bond.a as usize], &bond.block(r, r), 1.0);
            if let Some(b) = bond.b {
                add(&mut near[b as usize], &bond.block(s, s), 1.0);
            }
        }
        for &piece in live {
            near[piece] = inverse(&near[piece]);
        }
        let groups = self.groups(live, used);
        // What is still missing, and the way that makes it less.
        let mut left = vec![[0.0; 6]; count];
        let mut back = vec![[0.0; 6]; count];
        apply(&bonds, used, &self.x, &mut back);
        let mut goal = 0.0;
        for &piece in live {
            let mut force = double(extra[piece]);
            force[1] -= GRAVITY * self.masses[piece];
            goal += dot(force, force) * GOOD;
            for i in 0..6 {
                left[piece][i] = force.get(i).copied().unwrap_or(0.0) - back[piece][i];
            }
        }
        let sum = |a: &[V6], b: &[V6]| -> f64 {
            let products = live.iter().map(|&piece| {
                let pairs = a[piece].iter().zip(&b[piece]);
                pairs.map(|(a, b)| a * b).sum::<f64>()
            });
            products.sum()
        };
        let mut better = vec![[0.0; 6]; count];
        self.improve(live, &near, groups.as_ref(), &left, &mut better);
        let mut way = better.clone();
        let mut size = sum(&left, &better);
        for _ in 0..MOST_ROUNDS {
            if sum(&left, &left) <= goal {
                break;
            }
            apply(&bonds, used, &way, &mut back);
            let far = size / sum(&way, &back);
            if !far.is_finite() {
                break;
            }
            for &piece in live {
                for i in 0..6 {
                    self.x[piece][i] += far * way[piece][i];
                    left[piece][i] -= far * back[piece][i];
                }
            }
            self.improve(live, &near, groups.as_ref(), &left, &mut better);
            let next = sum(&left, &better);
            let keep = next / size;
            size = next;
            for &piece in live {
                for i in 0..6 {
                    way[piece][i] = better[piece][i] + keep * way[piece][i];
                }
            }
        }
    }

    /// Only pieces that hold on to each other make a group. What touches the others with a corner gets its own.
    fn groups(&self, live: &[usize], used: &[usize]) -> Option<Groups> {
        let bonds = &self.bonds;
        // About how large a side of it is.
        let face = |piece: usize| (self.masses[piece] / 2400.0).powf(2.0 / 3.0);
        let cell = |piece: usize| self.middles[piece].map(|at| (at / GROUP).floor() as i32);
        let mut roots: Vec<usize> = (0..self.middles.len()).collect();
        fn root(roots: &mut [usize], mut piece: usize) -> usize {
            while roots[piece] != piece {
                roots[piece] = roots[roots[piece]];
                piece = roots[piece];
            }
            piece
        }
        for bond in used.iter().map(|&bond| &bonds[bond]) {
            let a = bond.a as usize;
            if let Some(b) = bond.b.map(|b| b as usize)
                && f64::from(bond.area) > SMALL.min(0.15 * face(a).min(face(b)))
                && cell(a) == cell(b)
            {
                let (a, b) = (root(&mut roots, a), root(&mut roots, b));
                roots[a] = b;
            }
        }
        let mut known = HashMap::new();
        let mut of = vec![u32::MAX; self.middles.len()];
        let mut sums: Vec<(V3, f64)> = Vec::new();
        for &piece in live {
            let next = sums.len();
            let group = *known.entry(root(&mut roots, piece)).or_insert(next);
            if group == next {
                sums.push(([0.0; 3], 0.0));
            }
            sums[group].0 = added(sums[group].0, self.middles[piece]);
            sums[group].1 += 1.0;
            of[piece] = group as u32;
        }
        let mut arms = vec![[0.0; 3]; self.middles.len()];
        for &piece in live {
            let (sum, count) = sums[of[piece] as usize];
            arms[piece] = [0, 1, 2].map(|i| self.middles[piece][i] - sum[i] / count);
        }
        let mut blocks: HashMap<(usize, usize), M6> = HashMap::new();
        for bond in used.iter().map(|&bond| &bonds[bond]) {
            let own = of[bond.a as usize] as usize;
            let r = added(bond.arms[0], arms[bond.a as usize]);
            let mut put = |row: usize, column: usize, block: M6, sign: f64| {
                // The other half is the same.
                if row >= column {
                    add(blocks.entry((row, column)).or_default(), &block, sign);
                }
            };
            let Some(b) = bond.b.map(|b| b as usize) else {
                put(own, own, bond.block(r, r), 1.0);
                continue;
            };
            let other = of[b] as usize;
            if own == other {
                continue;
            }
            let s = added(bond.arms[1], arms[b]);
            put(own, own, bond.block(r, r), 1.0);
            put(other, other, bond.block(s, s), 1.0);
            put(own, other, bond.block(r, s), -1.0);
            put(other, own, bond.block(s, r), -1.0);
        }
        let count = sums.len();
        let mut entries = Vec::with_capacity(blocks.len() * 36);
        for (&(row, column), block) in &blocks {
            for (i, line) in block.iter().enumerate() {
                for (j, value) in line.iter().enumerate() {
                    if row != column || i >= j {
                        let diagonal = row == column && i == j;
                        let value = value * if diagonal { 1.0 + 1e-9 } else { 1.0 };
                        entries.push(Triplet::new(6 * row + i, 6 * column + j, value));
                    }
                }
            }
        }
        let side = 6 * count;
        let matrix =
            SparseColMat::<usize, f64>::try_new_from_triplets(side, side, &entries).ok()?;
        let solved = matrix.sp_cholesky(Side::Lower).ok()?;
        Some(Groups {
            count,
            of,
            arms,
            solved,
        })
    }

    /// A guess at what would take away what is left.
    fn improve(
        &self,
        live: &[usize],
        near: &[M6],
        groups: Option<&Groups>,
        left: &[V6],
        better: &mut [V6],
    ) {
        for &piece in live {
            for i in 0..6 {
                let pairs = near[piece][i].iter().zip(&left[piece]);
                better[piece][i] = pairs.map(|(a, b)| a * b).sum();
            }
        }
        let Some(groups) = groups else {
            return;
        };
        let mut sums = Mat::<f64>::zeros(6 * groups.count, 1);
        for &piece in live {
            let first = 6 * groups.of[piece] as usize;
            let (force, turn) = halves(&left[piece]);
            let turn = added(turn, cross(groups.arms[piece], force));
            for i in 0..3 {
                sums[(first + i, 0)] += force[i];
                sums[(first + 3 + i, 0)] += turn[i];
            }
        }
        let solved = groups.solved.solve(&sums);
        for &piece in live {
            let first = 6 * groups.of[piece] as usize;
            let turn = [3, 4, 5].map(|i| solved[(first + i, 0)]);
            let along = cross(turn, groups.arms[piece]);
            for i in 0..3 {
                better[piece][i] += solved[(first + i, 0)] + along[i];
                better[piece][3 + i] += turn[i];
            }
        }
    }
}

/// The forces that hold pieces back when they give way like `x`.
fn apply(bonds: &[Bond], used: &[usize], x: &[V6], forces: &mut [V6]) {
    forces.fill([0.0; 6]);
    for bond in used.iter().map(|&bond| &bonds[bond]) {
        let (force, turn) = bond.carries(x);
        let own = added(cross(bond.arms[0], force), turn);
        let a = &mut forces[bond.a as usize];
        for i in 0..3 {
            a[i] -= force[i];
            a[3 + i] -= own[i];
        }
        if let Some(b) = bond.b {
            let other = added(cross(bond.arms[1], force), turn);
            let b = &mut forces[b as usize];
            for i in 0..3 {
                b[i] += force[i];
                b[3 + i] += other[i];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Mat3, vec3};

    /// A row of cubes of concrete with a side of 1 m. The first one holds on to the ground.
    fn beam(count: u32) -> Loads {
        let patch = |x: f32| Patch {
            area: 1.0,
            middle: vec3(x, 0.0, 0.0),
            normal: Vec3::X,
            spread: Mat3::from_diagonal(vec3(0.0, 1.0, 1.0) / 12.0),
        };
        let breaks = Breaks::default();
        let piece = |index: u32| (index, vec3(index as f32, 0.0, 0.0), breaks);
        let mut bonds = vec![Bond::new([piece(0); 2], true, &patch(-0.5), 1.0, false)];
        bonds.extend((1..count).map(|index| {
            let pair = [piece(index - 1), piece(index)];
            Bond::new(pair, false, &patch(index as f32 - 0.5), 1.0, false)
        }));
        let pieces: Vec<_> = (0..count).map(|index| (piece(index).1, 2400.0)).collect();
        Loads::new(&pieces, Arc::new(bonds))
    }

    fn whole(loads: &Loads) -> Question {
        Question {
            broken: vec![false; loads.bonds.len()],
            held: vec![true; loads.middles.len()],
            extra: vec![Vec3::ZERO; loads.middles.len()],
        }
    }

    #[test]
    fn a_beam_carries_what_it_should() {
        let mut loads = beam(6);
        let question = whole(&loads);
        assert!(loads.answer(&question).is_empty());
        // By hand: the weight times half of the length, over what a square meter resists.
        let weight = 6.0 * 2400.0 * GRAVITY;
        let stress = weight * 3.0 * 6.0;
        let used = loads.bonds[0].used(&loads.x) * 3.8e6;
        assert!(
            (used / stress - 1.0).abs() < 0.02,
            "{used} instead of {stress}"
        );
        assert!(loads.bonds[5].used(&loads.x) * 20.0 < used / 3.8e6);
    }

    #[test]
    fn too_much_weight_breaks_it_at_the_wall() {
        let mut loads = beam(6);
        let mut question = whole(&loads);
        loads.answer(&question);
        assert!(loads.answer(&question).is_empty());
        question.extra[5] = Vec3::NEG_Y * 200_000.0;
        assert_eq!(loads.answer(&question).first(), Some(&0));
    }

    #[test]
    fn what_is_built_stands() {
        // 60 m far out would never hold.
        let mut loads = beam(60);
        let question = whole(&loads);
        for _ in 0..4 {
            assert!(loads.answer(&question).is_empty());
        }
    }
}
