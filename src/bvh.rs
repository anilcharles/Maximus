//! A tree of boxes, to find what a ray hits without testing everything.
//!
//! It is built on the processor, and read by an ordinary compute shader: see trace.wgsl. So rays
//! need no ray tracing hardware.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

/// The most things in a leaf.
const LEAF: usize = 4;
/// How many places are tried to cut a box in two.
const BINS: usize = 12;
/// Splits stop here, so that a shader's list of boxes to visit can't get too long. Must be less
/// than `STACK` in trace.wgsl.
const DEEPEST: u32 = 30;

/// Must match `Node` in trace.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug, PartialEq)]
pub struct Node {
    pub low: [f32; 3],
    /// Of a leaf: its first place in the order of things. Otherwise: the first of its two
    /// children, which are neighbours and always come after it.
    pub first: u32,
    pub high: [f32; 3],
    /// How many things a leaf has. 0 if it has children.
    pub count: u32,
}

/// The box around something.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub low: Vec3,
    pub high: Vec3,
}

impl Bounds {
    pub const NOTHING: Self = Self {
        low: Vec3::INFINITY,
        high: Vec3::NEG_INFINITY,
    };

    pub fn around(points: impl IntoIterator<Item = Vec3>) -> Self {
        (points.into_iter()).fold(Self::NOTHING, |bounds, point| {
            bounds.with(Self {
                low: point,
                high: point,
            })
        })
    }

    pub fn with(self, other: Self) -> Self {
        Self {
            low: self.low.min(other.low),
            high: self.high.max(other.high),
        }
    }

    pub fn center(self) -> Vec3 {
        (self.low + self.high) * 0.5
    }

    /// How likely a ray is to hit it.
    fn area(self) -> f32 {
        let size = (self.high - self.low).max(Vec3::ZERO);
        size.x * size.y + size.y * size.z + size.z * size.x
    }
}

impl Node {
    pub fn bounds(&self) -> Bounds {
        Bounds {
            low: self.low.into(),
            high: self.high.into(),
        }
    }

    fn set_bounds(&mut self, bounds: Bounds) {
        self.low = bounds.low.into();
        self.high = bounds.high.into();
    }
}

pub struct Tree {
    /// The first is the box around everything.
    pub nodes: Vec<Node>,
    /// The things in the order of the leaves.
    pub order: Vec<u32>,
}

impl Tree {
    /// A tree of the things with these boxes. Splits where rays have the least to test, from "On
    /// fast Construction of SAH-based Bounding Volume Hierarchies" (Wald, 2007).
    pub fn new(boxes: &[Bounds]) -> Self {
        let mut tree = Self {
            nodes: vec![Node::zeroed()],
            order: (0..boxes.len() as u32).collect(),
        };
        let mut work = vec![(0, 0..boxes.len(), 0)];
        while let Some((node, range, depth)) = work.pop() {
            let order = &mut tree.order[range.clone()];
            let around = |things: &[u32]| {
                let all = things.iter().map(|&thing| boxes[thing as usize]);
                all.fold(Bounds::NOTHING, Bounds::with)
            };
            tree.nodes[node].set_bounds(around(order));
            let left = if depth < DEEPEST {
                split(boxes, order)
            } else {
                None
            };
            if let Some(left) = left {
                let first = tree.nodes.len();
                tree.nodes[node].first = first as u32;
                tree.nodes.extend([Node::zeroed(); 2]);
                let middle = range.start + left;
                work.push((first, range.start..middle, depth + 1));
                work.push((first + 1, middle..range.end, depth + 1));
            } else {
                tree.nodes[node].first = range.start as u32;
                tree.nodes[node].count = range.len() as u32;
            }
        }
        tree
    }

    /// Follows things that moved, without choosing new splits.
    pub fn refit(&mut self, boxes: &[Bounds]) {
        // Children come after their parents, so this meets them first.
        for index in (0..self.nodes.len()).rev() {
            let node = self.nodes[index];
            let first = node.first as usize;
            let bounds = if node.count > 0 {
                let things = &self.order[first..first + node.count as usize];
                (things.iter()).fold(Bounds::NOTHING, |all, &thing| {
                    all.with(boxes[thing as usize])
                })
            } else if first > index {
                self.nodes[first]
                    .bounds()
                    .with(self.nodes[first + 1].bounds())
            } else {
                Bounds::NOTHING
            };
            self.nodes[index].set_bounds(bounds);
        }
    }
}

/// Puts the things of the left half first, and returns how many they are. `None` if they are
/// better kept together.
fn split(boxes: &[Bounds], order: &mut [u32]) -> Option<usize> {
    if order.len() <= 1 {
        return None;
    }
    let center = |thing: u32| boxes[thing as usize].center();
    let centers = Bounds::around(order.iter().map(|&thing| center(thing)));
    let size = centers.high - centers.low;
    let axis = size.max_position();
    if size[axis] <= 0.0 {
        // All in one place. A leaf can't hold many.
        return (order.len() > LEAF).then_some(order.len() / 2);
    }
    let bin = |thing: u32| {
        let part = (center(thing)[axis] - centers.low[axis]) / size[axis];
        ((part * BINS as f32) as usize).min(BINS - 1)
    };
    let mut bins = [(Bounds::NOTHING, 0usize); BINS];
    for &thing in &*order {
        let (bounds, count) = &mut bins[bin(thing)];
        *bounds = bounds.with(boxes[thing as usize]);
        *count += 1;
    }
    let cost = |bins: &[(Bounds, usize)]| {
        let all = |(a, m): (Bounds, usize), &(b, n): &(Bounds, usize)| (a.with(b), m + n);
        let (bounds, count) = bins.iter().fold((Bounds::NOTHING, 0), all);
        (count > 0).then(|| bounds.area() * count as f32)
    };
    let best = (1..BINS)
        .filter_map(|cut| Some((cost(&bins[..cut])? + cost(&bins[cut..])?, cut)))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    let (split_cost, cut) = best?;
    // Going through one more box costs about as much as testing one thing.
    let whole = cost(&bins)?;
    if order.len() <= LEAF && split_cost + whole / order.len() as f32 >= whole {
        return None;
    }
    let mut left = 0;
    for index in 0..order.len() {
        if bin(order[index]) < cut {
            order.swap(index, left);
            left += 1;
        }
    }
    Some(left)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::Random;

    fn boxes(random: &mut Random, count: usize) -> Vec<Bounds> {
        (0..count)
            .map(|_| {
                let low = random.direction() * random.between(0.0, 10.0);
                let high = low + random.direction().abs() * 0.5;
                Bounds { low, high }
            })
            .collect()
    }

    /// Every thing is in one leaf, and every box holds what is below it.
    fn check(tree: &Tree, boxes: &[Bounds]) {
        let mut found = vec![0; boxes.len()];
        for (index, node) in tree.nodes.iter().enumerate() {
            let holds = |inside: Bounds| assert_eq!(node.bounds().with(inside), node.bounds());
            let first = node.first as usize;
            if node.count > 0 {
                for &thing in &tree.order[first..first + node.count as usize] {
                    holds(boxes[thing as usize]);
                    found[thing as usize] += 1;
                }
            } else if !boxes.is_empty() {
                assert!(first > index);
                holds(tree.nodes[first].bounds());
                holds(tree.nodes[first + 1].bounds());
            }
        }
        assert!(found.iter().all(|count| *count == 1));
    }

    #[test]
    fn everything_is_in_the_tree_once() {
        let mut random = Random::new(1);
        for count in [0, 1, 2, 5, 100, 3000] {
            let mut known = boxes(&mut random, count);
            let mut tree = Tree::new(&known);
            check(&tree, &known);
            known = boxes(&mut random, count);
            tree.refit(&known);
            check(&tree, &known);
        }
    }

    #[test]
    fn things_in_one_place_are_still_split() {
        let same = vec![
            Bounds {
                low: Vec3::ZERO,
                high: Vec3::ONE
            };
            100
        ];
        let tree = Tree::new(&same);
        check(&tree, &same);
        assert!(tree.nodes.iter().all(|node| node.count as usize <= LEAF));
    }
}
