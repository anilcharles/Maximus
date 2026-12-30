//! A mesh that can be modelled: points, and faces with any number of corners.
//!
//! Every tool takes a mesh and gives back a new one. Nothing here knows about the editor.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, OnceLock},
};

use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

use crate::mesh::{Mesh, Vertex};

/// Two points, the lower one first.
pub type Edge = [u32; 2];

pub fn edge(a: u32, b: u32) -> Edge {
    [a.min(b), a.max(b)]
}

/// Faces that meet at less than this angle look like one round surface.
pub const SMOOTH: f32 = 35.0;
/// More than anyone can edit by hand, and few enough to open quickly.
const MOST_CORNERS: usize = 10_000_000;

#[derive(Clone, PartialEq, Debug)]
pub struct Solid {
    pub points: Vec<Vec3>,
    /// The points around each face, counter-clockwise as seen from outside.
    pub faces: Vec<Vec<u32>>,
    /// In degrees: see `SMOOTH`.
    pub smooth: f32,
}

/// Which faces are at each edge and each point.
pub struct Links {
    pub edges: BTreeMap<Edge, Vec<u32>>,
    pub around: Vec<Vec<u32>>,
}

/// A tool whose effect is in proportion to one number, such as the width of a bevel. The points
/// of `solid` are where they are for a width of 0.
#[derive(Clone, Debug)]
pub struct Change {
    solid: Solid,
    /// How far each point moves for each meter.
    moves: Vec<Vec3>,
    /// Faces would turn inside out beyond this.
    pub limit: f32,
    pub faces: BTreeSet<u32>,
    pub edges: BTreeSet<Edge>,
}

impl Change {
    fn new(solid: Solid, moves: Vec<Vec3>) -> Self {
        Self {
            solid,
            moves,
            limit: f32::INFINITY,
            faces: BTreeSet::new(),
            edges: BTreeSet::new(),
        }
    }

    /// Finds the largest amount that lets no edge shrink to less than nothing.
    fn with_limit(mut self) -> Self {
        for (a, b) in self.solid.faces.iter().flat_map(|face| sides(face)) {
            let [from, to] = [a, b].map(|point| self.solid.points[point as usize]);
            let [from_move, to_move] = [a, b].map(|point| self.moves[point as usize]);
            let along = (to - from).normalize_or_zero();
            let shrinks = (from_move - to_move).dot(along);
            if shrinks > 1e-6 {
                self.limit = self.limit.min((to - from).length() / shrinks);
            }
        }
        // Not quite, so that no two points are at the same place.
        self.limit *= 0.995;
        self
    }

    /// The way that the first part goes.
    pub fn direction(&self) -> Vec3 {
        let first = self
            .faces
            .first()
            .map(|&face| self.solid.faces[face as usize][0]);
        let point = first.or_else(|| self.edges.first().map(|edge| edge[0]));
        point.map_or(Vec3::Y, |point| self.moves[point as usize])
    }

    pub fn at(&self, amount: f32) -> Solid {
        let mut solid = self.solid.clone();
        for (point, by) in solid.points.iter_mut().zip(&self.moves) {
            *point += *by * amount;
        }
        solid
    }
}

/// Every two neighbouring points of a face, in its direction.
fn sides(face: &[u32]) -> impl Iterator<Item = (u32, u32)> + '_ {
    let next = face.iter().cycle().skip(1);
    face.iter().copied().zip(next.copied())
}

/// The corners before and after one of a face.
fn neighbours(face: &[u32], point: u32) -> Option<(u32, u32)> {
    let at = face.iter().position(|&corner| corner == point)?;
    let count = face.len();
    Some((face[(at + count - 1) % count], face[(at + 1) % count]))
}

/// Takes out what goes there and back again: a line, not a part of the surface.
fn without_lines(mut face: Vec<u32>) -> Vec<u32> {
    face.dedup();
    while face.len() > 1 && face.first() == face.last() {
        face.pop();
    }
    while let Some(at) =
        (0..face.len()).find(|&at| face.len() > 2 && face[at] == face[(at + 2) % face.len()])
    {
        let (a, b) = ((at + 1) % face.len(), (at + 2) % face.len());
        face.remove(a.max(b));
        face.remove(a.min(b));
    }
    face
}

/// The first two places in a face with the same point.
fn repeated(face: &[u32]) -> Option<(usize, usize)> {
    let mut known = HashMap::new();
    let mut places = face.iter().enumerate();
    places.find_map(|(at, point)| known.insert(point, at).map(|first| (first, at)))
}

/// Makes a face that touches itself at a point into one on each side of it, and drops what has
/// no size.
fn split(face: Vec<u32>, faces: &mut Vec<Vec<u32>>) {
    let mut face = without_lines(face);
    if let Some((from, to)) = repeated(&face) {
        let other = face.drain(from..to).collect();
        split(face, faces);
        split(other, faces);
    } else if face.len() >= 3 {
        faces.push(face);
    }
}

impl Solid {
    /// Joins the vertices that are at the same place, and pairs of triangles that were made as
    /// one square.
    pub fn from_mesh(mesh: &Mesh) -> Self {
        let mut solid = Self {
            points: Vec::new(),
            faces: Vec::new(),
            smooth: SMOOTH,
        };
        let mut known = HashMap::new();
        let mut point_of = Vec::new();
        for vertex in &mesh.vertices {
            let place = Vec3::from(vertex.position);
            let key = (place * 1e4).round().as_ivec3();
            let point = *known.entry(key).or_insert_with(|| {
                solid.points.push(place);
                solid.points.len() as u32 - 1
            });
            point_of.push(point);
        }
        let triangles: Vec<[u32; 3]> = (mesh.indices.as_chunks::<3>().0.iter())
            .map(|triangle| triangle.map(|index| point_of[index as usize]))
            .collect();
        for pair in triangles.chunks(2) {
            let is_real = |[a, b, c]: &[u32; 3]| a != b && b != c && c != a;
            if let [first, second] = pair
                && is_real(first)
                && is_real(second)
                && let Some(square) = joined(first, second)
            {
                solid.faces.push(square);
                continue;
            }
            let real = pair.iter().filter(|triangle| is_real(triangle));
            solid.faces.extend(real.map(|triangle| triangle.to_vec()));
        }
        solid
    }

    pub fn links(&self) -> Links {
        let mut edges: BTreeMap<Edge, Vec<u32>> = BTreeMap::new();
        let mut around = vec![Vec::new(); self.points.len()];
        for (index, face) in self.faces.iter().enumerate() {
            for (a, b) in sides(face) {
                edges.entry(edge(a, b)).or_default().push(index as u32);
                around[a as usize].push(index as u32);
            }
        }
        Links { edges, around }
    }

    /// The direction a face looks in, as long as twice its area. From "Computing the plane
    /// equation of an arbitrary polygon" (Newell, in Sutherland et al., 1974).
    fn area(&self, face: &[u32]) -> Vec3 {
        let first = self.points[face[0] as usize];
        sides(face)
            .map(|(a, b)| (self.points[a as usize] - first).cross(self.points[b as usize] - first))
            .sum()
    }

    pub fn normal(&self, face: u32) -> Vec3 {
        self.area(&self.faces[face as usize]).normalize_or_zero()
    }

    pub fn center(&self, points: impl IntoIterator<Item = u32>) -> Vec3 {
        let mut count = 0;
        let points = points.into_iter().inspect(|_| count += 1);
        let sum: Vec3 = points.map(|point| self.points[point as usize]).sum();
        sum / count.max(1) as f32
    }

    /// The same shape, with its points moved.
    pub fn moved(&self, points: &BTreeSet<u32>, by: Mat4) -> Self {
        let mut solid = self.clone();
        for &point in points {
            let place = &mut solid.points[point as usize];
            *place = by.transform_point3(*place);
        }
        solid
    }

    pub fn scaled(mut self, by: Vec3) -> Self {
        self.points.iter_mut().for_each(|point| *point *= by);
        self
    }

    /// Checks what came from a file or an AI tool.
    pub fn check(self) -> Result<Self, String> {
        let corners: usize = self.faces.iter().map(Vec::len).sum();
        if corners > MOST_CORNERS || self.points.len() > MOST_CORNERS {
            return Err("a mesh is too large".into());
        }
        if !self.points.iter().all(|point| point.is_finite()) || !self.smooth.is_finite() {
            return Err("a mesh has a number that is too large".into());
        }
        for face in &self.faces {
            let unique: BTreeSet<_> = face.iter().collect();
            if face.len() < 3 || unique.len() != face.len() {
                return Err("a face of a mesh needs three or more different points".into());
            }
            if face
                .iter()
                .any(|&point| point as usize >= self.points.len())
            {
                return Err("a face of a mesh uses a point that doesn't exist".into());
            }
        }
        Ok(self)
    }

    /// Drops the faces that have no size any more, and the points that no face uses. A face that
    /// touches itself becomes several. Returns where each point went.
    fn tidy(&mut self) -> Vec<Option<u32>> {
        let faces = std::mem::take(&mut self.faces);
        for face in faces {
            split(face, &mut self.faces);
        }
        let mut used = vec![false; self.points.len()];
        for &point in self.faces.iter().flatten() {
            used[point as usize] = true;
        }
        let mut kept = 0;
        let moved: Vec<_> = (used.iter())
            .map(|used| {
                used.then(|| {
                    kept += 1;
                    kept - 1
                })
            })
            .collect();
        let mut used = used.iter();
        self.points.retain(|_| *used.next().unwrap_or(&false));
        for point in self.faces.iter_mut().flatten() {
            *point = moved[*point as usize].expect("points of faces are used");
        }
        moved
    }

    /// The directed edges of some faces that none of the others share.
    fn border(&self, faces: &BTreeSet<u32>) -> Vec<(u32, u32)> {
        let all: BTreeSet<(u32, u32)> = (faces.iter())
            .flat_map(|&face| sides(&self.faces[face as usize]))
            .collect();
        let alone = all.iter().filter(|(a, b)| !all.contains(&(*b, *a)));
        alone.copied().collect()
    }

    /// Groups of faces that touch each other.
    fn groups(&self, faces: &BTreeSet<u32>) -> Vec<BTreeSet<u32>> {
        let mut at: HashMap<u32, Vec<u32>> = HashMap::new();
        for &face in faces {
            for &point in &self.faces[face as usize] {
                at.entry(point).or_default().push(face);
            }
        }
        let mut left = faces.clone();
        let mut groups = Vec::new();
        while let Some(first) = left.pop_first() {
            let mut group = BTreeSet::from([first]);
            let mut open = vec![first];
            while let Some(face) = open.pop() {
                for point in &self.faces[face as usize] {
                    for next in &at[point] {
                        if left.remove(next) {
                            group.insert(*next);
                            open.push(*next);
                        }
                    }
                }
            }
            groups.push(group);
        }
        groups
    }

    /// Gives faces points of their own, joined to the old ones by new faces around them. Also
    /// returns the old point of each new one.
    fn lift(&mut self, faces: &BTreeSet<u32>) -> BTreeMap<u32, u32> {
        let border = self.border(faces);
        let mut copies = BTreeMap::new();
        for &face in faces {
            for corner in &mut self.faces[face as usize] {
                *corner = *copies.entry(*corner).or_insert_with(|| {
                    self.points.push(self.points[*corner as usize]);
                    self.points.len() as u32 - 1
                });
            }
        }
        for (a, b) in border {
            self.faces.push(vec![a, b, copies[&b], copies[&a]]);
        }
        copies
    }

    /// Pulls faces out, with new sides around them. Neighbouring faces stay together.
    pub fn extrude(&self, faces: &BTreeSet<u32>) -> Result<Change, &'static str> {
        if faces.is_empty() {
            return Err("Select one or more faces to extrude.");
        }
        let (mut solid, mut moves) = (self.clone(), vec![Vec3::ZERO; self.points.len()]);
        for group in self.groups(faces) {
            let copies = solid.lift(&group);
            moves.resize(solid.points.len(), Vec3::ZERO);
            let total: Vec3 = group
                .iter()
                .map(|&f| self.area(&self.faces[f as usize]))
                .sum();
            let size: f32 = (group.iter())
                .map(|&f| self.area(&self.faces[f as usize]).length())
                .sum();
            let has_direction = total.length() > size * 0.05;
            if !has_direction {
                // Faces all around have no common direction, so each point follows its own.
                for &face in &group {
                    let normal = self.normal(face);
                    for old in &self.faces[face as usize] {
                        moves[copies[old] as usize] += normal;
                    }
                }
            }
            for &copy in copies.values() {
                let by = &mut moves[copy as usize];
                *by = if has_direction { total } else { *by }.normalize_or_zero();
            }
        }
        let moved = solid.tidy();
        let mut change = Change::new(solid, kept(&moves, &moved));
        change.faces = faces.clone();
        Ok(change)
    }

    /// Makes the surface larger at edges on its border.
    pub fn extrude_edges(&self, edges: &BTreeSet<Edge>) -> Result<Change, &'static str> {
        let mut solid = self.clone();
        let mut copies: BTreeMap<u32, u32> = BTreeMap::new();
        let mut moves = vec![Vec3::ZERO; self.points.len()];
        let mut new = BTreeSet::new();
        for (known, faces) in self.links().edges {
            let [face] = faces[..] else { continue };
            if !edges.contains(&known) {
                continue;
            }
            let mut directed = sides(&self.faces[face as usize]);
            let (a, b) = (directed.find(|&(a, b)| edge(a, b) == known)).expect("it is its edge");
            let along = self.points[b as usize] - self.points[a as usize];
            let out = along.cross(self.normal(face)).normalize_or_zero();
            let [a2, b2] = [a, b].map(|old| {
                let copy = *copies.entry(old).or_insert_with(|| {
                    solid.points.push(self.points[old as usize]);
                    moves.push(Vec3::ZERO);
                    moves.len() as u32 - 1
                });
                moves[copy as usize] += out;
                copy
            });
            solid.faces.push(vec![b, a, a2, b2]);
            new.insert(edge(a2, b2));
        }
        if new.is_empty() {
            return Err("Select an edge on the border of an open surface to extrude, or a face.");
        }
        for by in &mut moves {
            *by = by.normalize_or_zero();
        }
        let mut change = Change::new(solid, moves);
        change.edges = new;
        Ok(change)
    }

    /// Makes a smaller copy of faces inside of them. Neighbouring faces stay together.
    pub fn inset(&self, faces: &BTreeSet<u32>) -> Result<Change, &'static str> {
        if faces.is_empty() {
            return Err("Select one or more faces to inset.");
        }
        let border = self.border(faces);
        if border.is_empty() {
            return Err("There is no border to inset when every face is selected.");
        }
        let mut solid = self.clone();
        let copies = solid.lift(faces);
        let mut inwards: BTreeMap<u32, Vec<Vec3>> = BTreeMap::new();
        for (a, b) in border {
            let is_here = |&&face: &&u32| sides(&self.faces[face as usize]).any(|s| s == (a, b));
            let face = *faces
                .iter()
                .find(is_here)
                .expect("borders are of these faces");
            let along = self.points[b as usize] - self.points[a as usize];
            let inward = self.normal(face).cross(along).normalize_or_zero();
            for point in [a, b] {
                inwards.entry(point).or_default().push(inward);
            }
        }
        let mut moves = vec![Vec3::ZERO; solid.points.len()];
        for (point, inwards) in inwards {
            moves[copies[&point] as usize] = away_from(&inwards);
        }
        let moved = solid.tidy();
        let mut change = Change::new(solid, kept(&moves, &moved)).with_limit();
        change.faces = faces.clone();
        Ok(change)
    }

    /// Replaces edges with faces: one for a flat edge, more for a round one.
    pub fn bevel(&self, edges: &BTreeSet<Edge>, segments: u32) -> Result<Change, &'static str> {
        let links = self.links();
        let directed: HashMap<(u32, u32), u32> = (self.faces.iter().enumerate())
            .flat_map(|(index, face)| sides(face).map(move |side| (side, index as u32)))
            .collect();
        // Where more than two faces meet, or two that don't look the same way, there is no telling
        // what is inside.
        let is_clear = |&[a, b]: &Edge, faces: &[u32]| {
            faces.len() == 1
                || faces.len() == 2
                    && directed.contains_key(&(a, b))
                    && directed.contains_key(&(b, a))
        };
        let unclear: BTreeSet<u32> = (links.edges.iter())
            .filter(|(edge, faces)| !is_clear(edge, faces))
            .flat_map(|(edge, _)| *edge)
            .collect();
        let is_sound = |edge: &Edge| {
            links.edges.get(edge).is_some_and(|faces| faces.len() == 2)
                && !edge.iter().any(|point| unclear.contains(point))
        };
        let selected = edges;
        let is_between = |edge: &Edge| links.edges.get(edge).is_some_and(|f| f.len() > 1);
        let edges: BTreeSet<Edge> = edges.iter().copied().filter(is_sound).collect();
        if edges.is_empty() {
            return Err(match selected.iter().any(is_between) {
                true => {
                    "Edges can't be beveled where more than two faces meet, or some are flipped."
                }
                false => "Select one or more edges between two faces to bevel.",
            });
        }
        let mut bevel = Bevel {
            solid: self,
            directed,
            normals: (0..self.faces.len() as u32)
                .map(|f| self.normal(f))
                .collect(),
            segments: segments.max(1),
            edges,
            new: self.clone(),
            moves: vec![Vec3::ZERO; self.points.len()],
            corners: HashMap::new(),
            slides: HashMap::new(),
            arcs: HashMap::new(),
        };
        let touched: BTreeSet<u32> = bevel.edges.iter().flatten().copied().collect();
        let mut caps = Vec::new();
        for &point in &touched {
            for fan in bevel.fans(point, &links.around[point as usize]) {
                bevel.go_around(point, &fan, &mut caps);
            }
        }
        for (index, face) in self.faces.iter().enumerate() {
            let corners = face.iter().flat_map(|&point| {
                let known = bevel.corners.get(&(index as u32, point));
                known.cloned().unwrap_or_else(|| vec![point])
            });
            bevel.new.faces[index] = corners.collect();
        }
        let first = bevel.new.faces.len();
        for &[u, v] in &bevel.edges {
            let [left, right] = [bevel.directed[&(u, v)], bevel.directed[&(v, u)]];
            let [at_u, at_v] = [u, v].map(|point| {
                let end = |face| bevel.corners[&(face, point)][0];
                bevel.arc(end(left), end(right))
            });
            for step in 0..at_u.len() - 1 {
                let strip = vec![at_v[step], at_u[step], at_u[step + 1], at_v[step + 1]];
                bevel.new.faces.push(strip);
            }
        }
        bevel.new.faces.extend(caps);
        let (mut solid, moves) = (bevel.new, bevel.moves);
        let added = solid.faces.len() - first;
        let moved = solid.tidy();
        let mut change = Change::new(solid, kept(&moves, &moved)).with_limit();
        let count = change.solid.faces.len();
        change.faces = (count.saturating_sub(added) as u32..count as u32).collect();
        change.edges = (change.faces.iter())
            .flat_map(|&face| sides(&change.solid.faces[face as usize]))
            .map(|(a, b)| edge(a, b))
            .collect();
        Ok(change)
    }

    /// The edges that a cut across an edge goes through, from one side of each square to the
    /// other. They all point the same way. Also whether it comes back to where it started.
    pub fn ring(&self, start: Edge, links: &Links) -> (Vec<(u32, u32)>, bool) {
        let first = (start[0], start[1]);
        let mut ring = vec![first];
        let mut seen = BTreeSet::new();
        let Some(faces) = links.edges.get(&start) else {
            return (ring, false);
        };
        for (way, &face) in faces.iter().take(2).enumerate() {
            let (mut at, mut face) = (first, face);
            while let [a, b, c, d] = self.faces[face as usize][..]
                && seen.insert(face)
            {
                let corners = [a, b, c, d];
                let side =
                    (0..4).find(|&i| edge(corners[i], corners[(i + 1) % 4]) == edge(at.0, at.1));
                let Some(side) = side else { break };
                let [p, q] = [3, 2].map(|step| corners[(side + step) % 4]);
                at = if corners[side] == at.0 {
                    (p, q)
                } else {
                    (q, p)
                };
                if edge(at.0, at.1) == start {
                    return (ring, true);
                }
                if way == 0 {
                    ring.push(at);
                } else {
                    ring.insert(0, at);
                }
                let next = links.edges[&edge(at.0, at.1)].iter();
                match next.copied().find(|&next| next != face) {
                    Some(next) => face = next,
                    None => break,
                }
            }
        }
        (ring, false)
    }

    /// Cuts around the mesh, through every edge of `ring`. A single cut is at `place`, from 0 to 1
    /// along each edge. More of them are the same distance apart.
    pub fn cut(&self, start: Edge, place: f32, cuts: u32) -> (Self, BTreeSet<Edge>) {
        let (ring, closed) = self.ring(start, &self.links());
        let mut solid = self.clone();
        let mut new: HashMap<Edge, Vec<u32>> = HashMap::new();
        for &(a, b) in &ring {
            let [from, to] = [a, b].map(|point| self.points[point as usize]);
            let first = solid.points.len() as u32;
            for cut in 1..=cuts {
                let part = match cuts {
                    1 => place,
                    _ => cut as f32 / (cuts + 1) as f32,
                };
                solid.points.push(from.lerp(to, part));
            }
            let mut points: Vec<_> = (first..first + cuts).collect();
            if a > b {
                points.reverse();
            }
            new.insert(edge(a, b), points);
        }
        // From the first point of an edge to the last, in the direction of the ring.
        let row = |(a, b): (u32, u32)| {
            let mut middle = new[&edge(a, b)].clone();
            if a > b {
                middle.reverse();
            }
            [vec![a], middle, vec![b]].concat()
        };
        let mut lines = BTreeSet::new();
        let mut squares: HashMap<BTreeSet<u32>, (Vec<u32>, Vec<u32>)> = HashMap::new();
        for index in 0..ring.len() - usize::from(!closed) {
            let (from, to) = (row(ring[index]), row(ring[(index + 1) % ring.len()]));
            let (a, b) = (ring[index], ring[(index + 1) % ring.len()]);
            for cut in 1..=cuts as usize {
                lines.insert(edge(from[cut], to[cut]));
            }
            squares.insert(BTreeSet::from([a.0, a.1, b.0, b.1]), (from, to));
        }
        let mut faces = Vec::new();
        for face in &solid.faces {
            let square = match face.len() {
                4 => squares.get(&face.iter().copied().collect()),
                _ => None,
            };
            let Some((from, to)) = square else {
                faces.push(face.clone());
                continue;
            };
            let same_way = sides(face).any(|side| side == (from[0], from[from.len() - 1]));
            for part in 0..=cuts as usize {
                let mut corners = vec![from[part], from[part + 1], to[part + 1], to[part]];
                if !same_way {
                    corners.reverse();
                }
                faces.push(corners);
            }
        }
        solid.faces = faces;
        solid.insert(&new);
        (solid, lines)
    }

    /// Puts new points on edges, in the order from the lower to the higher point of each.
    fn insert(&mut self, new: &HashMap<Edge, Vec<u32>>) {
        for face in &mut self.faces {
            let corners = sides(face).flat_map(|(a, b)| {
                let mut points = new.get(&edge(a, b)).cloned().unwrap_or_default();
                if a > b {
                    points.reverse();
                }
                [vec![a], points].concat()
            });
            *face = corners.collect();
        }
    }

    /// Splits each face into one square for each of its corners.
    pub fn subdivide(&self, faces: &BTreeSet<u32>) -> (Self, BTreeSet<u32>) {
        let mut solid = self.clone();
        let mut middles: HashMap<Edge, Vec<u32>> = HashMap::new();
        for (a, b) in faces
            .iter()
            .flat_map(|&face| sides(&self.faces[face as usize]))
        {
            middles.entry(edge(a, b)).or_insert_with(|| {
                solid.points.push(self.center([a, b]));
                vec![solid.points.len() as u32 - 1]
            });
        }
        solid.insert(&middles);
        let mut result = Vec::new();
        let mut new = BTreeSet::new();
        for (index, face) in self.faces.iter().enumerate() {
            if !faces.contains(&(index as u32)) {
                result.push(std::mem::take(&mut solid.faces[index]));
                continue;
            }
            solid.points.push(self.center(face.iter().copied()));
            let center = solid.points.len() as u32 - 1;
            for &point in face {
                let (before, after) = neighbours(face, point).expect("it is a corner");
                let [before, after] = [before, after].map(|other| middles[&edge(point, other)][0]);
                new.insert(result.len() as u32);
                result.push(vec![before, point, after, center]);
            }
        }
        solid.faces = result;
        (solid, new)
    }

    /// Splits every face that has two of the points, along a line between them.
    pub fn connect(&self, points: &BTreeSet<u32>) -> Result<(Self, BTreeSet<Edge>), &'static str> {
        let mut solid = self.clone();
        let mut new = BTreeSet::new();
        for index in 0..self.faces.len() {
            let face = &self.faces[index];
            let count = face.len();
            let chosen: Vec<_> = (0..count).filter(|&i| points.contains(&face[i])).collect();
            let apart = |&(i, j): &(usize, usize)| j - i > 1 && j - i < count - 1;
            let mut pairs = (chosen.iter())
                .flat_map(|&i| chosen.iter().filter(move |&&j| j > i).map(move |&j| (i, j)));
            let Some((i, j)) = pairs.find(apart) else {
                continue;
            };
            new.insert(edge(face[i], face[j]));
            solid.faces.push([&face[j..], &face[..=i]].concat());
            solid.faces[index] = face[i..=j].to_vec();
        }
        if new.is_empty() {
            return Err("Select two points of the same face that have no edge between them.");
        }
        Ok((solid, new))
    }

    /// Joins points into one, in the middle between them. Also returns that point.
    pub fn merge(&self, points: &BTreeSet<u32>) -> Result<(Self, Option<u32>), &'static str> {
        let (Some(&first), true) = (points.first(), points.len() > 1) else {
            return Err("Select two or more points to merge.");
        };
        let mut solid = self.clone();
        solid.points[first as usize] = self.center(points.iter().copied());
        for corner in solid.faces.iter_mut().flatten() {
            if points.contains(corner) {
                *corner = first;
            }
        }
        let moved = solid.tidy();
        Ok((solid, moved[first as usize]))
    }

    pub fn without(&self, faces: &BTreeSet<u32>) -> Self {
        let mut solid = self.clone();
        let mut index = 0;
        solid.faces.retain(|_| {
            index += 1;
            !faces.contains(&(index - 1))
        });
        solid.tidy();
        solid
    }

    /// Takes edges away without leaving a hole, by joining the faces beside them.
    pub fn dissolve(&self, edges: &BTreeSet<Edge>) -> Result<Self, &'static str> {
        /// The face that this one is a part of by now.
        fn now(joined: &[u32], mut face: u32) -> usize {
            while joined[face as usize] != face {
                face = joined[face as usize];
            }
            face as usize
        }
        let links = self.links();
        let mut solid = self.clone();
        let mut joined: Vec<u32> = (0..self.faces.len() as u32).collect();
        for edge in edges {
            let &[a, b] = edge;
            let near = links.edges.get(edge).into_iter().flatten();
            let near: BTreeSet<usize> = near.map(|&face| now(&joined, face)).collect();
            let with = |from, to| {
                let has = |face: &usize| sides(&solid.faces[*face]).any(|side| side == (from, to));
                near.iter().copied().find(has)
            };
            let (Some(first), Some(second)) = (with(a, b), with(b, a)) else {
                continue;
            };
            if first == second {
                continue;
            }
            // Both start behind the edge, and end in front of it.
            let from = |face: &[u32], point| {
                let at = face.iter().position(|&corner| corner == point).unwrap_or(0);
                [&face[at..], &face[..at]].concat()
            };
            let mut whole = from(&solid.faces[first], b);
            let other = from(&solid.faces[second], a);
            whole.extend(&other[1..other.len() - 1]);
            let whole = without_lines(whole);
            // A face can't have a hole in it, or lie on its own back.
            if whole.len() < 3 || repeated(&whole).is_some() {
                continue;
            }
            solid.faces[first] = whole;
            // Its place is kept, so that the other numbers stay the same.
            solid.faces[second].clear();
            joined[second] = first as u32;
        }
        if solid.faces == self.faces {
            let is_between = |edge: &Edge| links.edges.get(edge).is_some_and(|f| f.len() > 1);
            return Err(match edges.iter().any(is_between) {
                true => "These edges can't be dissolved without leaving a hole.",
                false => "Select one or more edges between two faces to dissolve.",
            });
        }
        // Points in the middle of a line that was left over.
        for &point in edges.iter().flatten().collect::<BTreeSet<_>>() {
            let near = links.around[point as usize].iter();
            let faces: BTreeSet<usize> = near.map(|&face| now(&joined, face)).collect();
            let corners = || {
                let faces = faces.iter().map(|&face| &solid.faces[face]);
                faces.filter_map(|face| Some((face.len(), neighbours(face, point)?)))
            };
            let ends: BTreeSet<u32> = corners().flat_map(|(_, (a, b))| [a, b]).collect();
            if ends.len() == 2 && corners().all(|(count, _)| count > 3) {
                for face in faces {
                    solid.faces[face].retain(|&corner| corner != point);
                }
            }
        }
        solid.tidy();
        Ok(solid)
    }

    /// Closes the holes that any of the points are at. Also returns the new faces.
    pub fn fill(&self, points: &BTreeSet<u32>) -> Result<(Self, BTreeSet<u32>), &'static str> {
        let all = (0..self.faces.len() as u32).collect();
        // Around a hole, the other way.
        let mut next: BTreeMap<u32, u32> = (self.border(&all).into_iter())
            .map(|(a, b)| (b, a))
            .collect();
        let mut solid = self.clone();
        while let Some((start, mut at)) = next.pop_first() {
            let mut hole = vec![start];
            while at != start {
                hole.push(at);
                match next.remove(&at) {
                    Some(after) => at = after,
                    None => break,
                }
            }
            if at == start && hole.len() > 2 && hole.iter().any(|point| points.contains(point)) {
                solid.faces.push(hole);
            }
        }
        let new: BTreeSet<_> = (self.faces.len() as u32..solid.faces.len() as u32).collect();
        if new.is_empty() {
            return Err("Select an edge of a hole to fill it.");
        }
        Ok((solid, new))
    }

    /// Turns faces around, so that they are seen from the other side.
    /// Replaces one half of the mesh with the mirror image of the other, along x, y or z from
    /// the object's middle. The half on the positive side is kept, if there is one. Faces across
    /// the middle are cut there.
    pub fn symmetrize(&self, axis: usize) -> Self {
        const NEAR: f32 = 1e-4;
        let positive = self.points.iter().any(|point| point[axis] > NEAR);
        let side = if positive { 1.0 } else { -1.0 };
        let height = |point: Vec3| match point[axis] * side {
            height if height.abs() <= NEAR => 0.0,
            height => height,
        };
        let mut solid = self.clone();
        for point in &mut solid.points {
            if height(*point) == 0.0 {
                point[axis] = 0.0;
            }
        }
        // Where edges cross the middle. Faces on both sides of an edge use the same point.
        let mut crossings: HashMap<Edge, u32> = HashMap::new();
        let mut kept = Vec::new();
        for face in &self.faces {
            let mut left = Vec::new();
            for (a, b) in sides(face) {
                let [from, to] = [a, b].map(|point| height(self.points[point as usize]));
                if from >= 0.0 {
                    left.push(a);
                }
                if from * to < 0.0 {
                    let crossing = *crossings.entry(edge(a, b)).or_insert_with(|| {
                        let [low, high] = edge(a, b).map(|point| self.points[point as usize]);
                        let [h0, h1] = [low, high].map(height);
                        let mut place = low.lerp(high, h0 / (h0 - h1));
                        place[axis] = 0.0;
                        solid.points.push(place);
                        solid.points.len() as u32 - 1
                    });
                    left.push(crossing);
                }
            }
            // A face that lies in the middle would end up inside.
            let is_flat = left
                .iter()
                .all(|&point| solid.points[point as usize][axis] == 0.0);
            if left.len() >= 3 && !is_flat {
                kept.push(left);
            }
        }
        let mut images: HashMap<u32, u32> = HashMap::new();
        let mut mirrored = Vec::new();
        for face in &kept {
            let image = face.iter().rev().map(|&point| {
                let mut place = solid.points[point as usize];
                if place[axis] == 0.0 {
                    return point;
                }
                *images.entry(point).or_insert_with(|| {
                    place[axis] = -place[axis];
                    solid.points.push(place);
                    solid.points.len() as u32 - 1
                })
            });
            mirrored.push(image.collect());
        }
        kept.append(&mut mirrored);
        solid.faces = kept;
        solid.tidy();
        solid
    }

    /// Splits every face into squares and rounds the whole shape. Catmull and Clark, "Recursively
    /// generated B-spline surfaces on arbitrary topological meshes" (1978). The border of an open
    /// surface only follows itself.
    pub fn subdivide_smooth(&self) -> Self {
        let links = self.links();
        let count = self.points.len();
        let mut solid = self.clone();
        let centers: Vec<Vec3> = (self.faces.iter())
            .map(|face| self.center(face.iter().copied()))
            .collect();
        let middle = |[a, b]: Edge| (self.points[a as usize] + self.points[b as usize]) / 2.0;
        // The other ends of the edges at each point, and of those that stay sharp.
        let mut ends = vec![Vec::new(); count];
        let mut sharp = vec![Vec::new(); count];
        let mut on_edge: HashMap<Edge, u32> = HashMap::new();
        for (&known, faces) in &links.edges {
            let [a, b] = known;
            let place = match faces[..] {
                [left, right] => {
                    (middle(known) * 2.0 + centers[left as usize] + centers[right as usize]) / 4.0
                }
                _ => {
                    sharp[a as usize].push(b);
                    sharp[b as usize].push(a);
                    middle(known)
                }
            };
            ends[a as usize].push(b);
            ends[b as usize].push(a);
            on_edge.insert(known, solid.points.len() as u32);
            solid.points.push(place);
        }
        for point in 0..count {
            let old = self.points[point];
            let at = |other: &u32| self.points[*other as usize];
            solid.points[point] = match sharp[point][..] {
                [] if !links.around[point].is_empty() => {
                    let faces = &links.around[point];
                    let valence = ends[point].len() as f32;
                    let of_faces: Vec3 = faces.iter().map(|&f| centers[f as usize]).sum::<Vec3>()
                        / faces.len() as f32;
                    let of_edges: Vec3 = (ends[point].iter())
                        .map(|other| (old + at(other)) / 2.0)
                        .sum::<Vec3>()
                        / valence;
                    (of_faces + of_edges * 2.0 + old * (valence - 3.0)) / valence
                }
                [a, b] => old * 0.75 + (at(&a) + at(&b)) * 0.125,
                // A corner where borders or surfaces meet stays.
                _ => old,
            };
        }
        solid.faces = Vec::new();
        for (index, face) in self.faces.iter().enumerate() {
            let center = solid.points.len() as u32;
            solid.points.push(centers[index]);
            for (at, &point) in face.iter().enumerate() {
                let before = face[(at + face.len() - 1) % face.len()];
                let after = face[(at + 1) % face.len()];
                solid.faces.push(vec![
                    point,
                    on_edge[&edge(point, after)],
                    center,
                    on_edge[&edge(before, point)],
                ]);
            }
        }
        solid.tidy();
        solid
    }

    /// The holes that some edges go around, each as its points in the order that new faces there
    /// have to use them.
    fn holes(&self, edges: &BTreeSet<Edge>) -> Option<Vec<Vec<u32>>> {
        let links = self.links();
        let mut next: BTreeMap<u32, u32> = BTreeMap::new();
        for known in edges {
            let [face] = links.edges.get(known)?[..] else {
                return None;
            };
            let (a, b) = sides(&self.faces[face as usize]).find(|&(a, b)| edge(a, b) == *known)?;
            // The other way than the face that is there.
            if next.insert(b, a).is_some() {
                return None;
            }
        }
        loops(next)
    }

    /// Joins two openings with a ring of squares: two selected parts of the surface, which are
    /// taken away, or the edges around two holes. Both need the same number of points.
    pub fn bridge(
        &self,
        faces: &BTreeSet<u32>,
        edges: &BTreeSet<Edge>,
    ) -> Result<(Self, BTreeSet<u32>), &'static str> {
        const WHAT: &str = "Select two faces, or the edges around two holes, to bridge.";
        let ends = if faces.is_empty() {
            self.holes(edges)
        } else {
            loops(self.border(faces).into_iter().collect())
        };
        let Some([first, second]) = ends.as_deref() else {
            return Err(WHAT);
        };
        let count = first.len();
        if second.len() != count {
            return Err("Both sides of a bridge need the same number of points.");
        }
        if first.iter().any(|point| second.contains(point)) {
            return Err("The two sides of a bridge can't touch.");
        }
        let place = |point: u32| self.points[point as usize];
        // The second goes around the other way. Where it starts decides how twisted it is.
        let partner = |start: usize, at: usize| second[(start + count - at % count) % count];
        let length = |start: usize| -> f32 {
            (0..count)
                .map(|at| place(first[at]).distance_squared(place(partner(start, at))))
                .sum()
        };
        // Looking at every start takes too long for very long borders.
        if count > 2000 {
            return Err("A bridge can have up to 2000 points on each side.");
        }
        let start = (0..count)
            .min_by(|&a, &b| length(a).total_cmp(&length(b)))
            .ok_or(WHAT)?;
        let mut solid = self.clone();
        solid.faces = (self.faces.iter().enumerate())
            .filter(|(index, _)| !faces.contains(&(*index as u32)))
            .map(|(_, face)| face.clone())
            .collect();
        let before = solid.faces.len();
        for at in 0..count {
            solid.faces.push(vec![
                first[at],
                first[(at + 1) % count],
                partner(start, at + 1),
                partner(start, at),
            ]);
        }
        solid.tidy();
        let added = solid.faces.len().saturating_sub(before);
        let all = solid.faces.len() as u32;
        Ok((solid, (all - added as u32..all).collect()))
    }

    pub fn flip(&self, faces: &BTreeSet<u32>) -> Self {
        let mut solid = self.clone();
        for &face in faces {
            solid.faces[face as usize].reverse();
        }
        solid
    }

    /// The edges that go on in the same direction as one, or around the same hole.
    pub fn loop_of(&self, start: Edge, links: &Links) -> BTreeSet<Edge> {
        let mut found = BTreeSet::from([start]);
        let faces_of = |edge: &Edge| links.edges.get(edge).map_or(&[][..], |faces| &faces[..]);
        for first in [start[0], start[1]] {
            let (mut at, mut last) = (first, start);
            loop {
                let beside = faces_of(&last);
                let on_border = beside.len() == 1;
                let near: BTreeSet<Edge> = (links.around[at as usize].iter())
                    .filter_map(|&face| neighbours(&self.faces[face as usize], at))
                    .flat_map(|(before, after)| [edge(before, at), edge(at, after)])
                    .collect();
                let mut goes_on = near.iter().filter(|&&next| {
                    let faces = faces_of(&next);
                    next != last
                        && if on_border {
                            faces.len() == 1
                        } else {
                            faces.len() == 2 && !faces.iter().any(|face| beside.contains(face))
                        }
                });
                let (Some(&next), None) = (goes_on.next(), goes_on.next()) else {
                    break;
                };
                if !on_border && near.len() != 4 || !found.insert(next) {
                    break;
                }
                at = if next[0] == at { next[1] } else { next[0] };
                last = next;
            }
        }
        found
    }

    /// The triangles of a face, each as places in its list of points. From "Triangulation by Ear
    /// Clipping" (Eberly, 2002).
    pub fn triangles(&self, face: &[u32]) -> Vec<[usize; 3]> {
        if face.len() == 3 {
            return vec![[0, 1, 2]];
        }
        let up = self.area(face);
        let place = |corner: usize| self.points[face[corner] as usize];
        let turn =
            |a: usize, b: usize, c: usize| (place(b) - place(a)).cross(place(c) - place(a)).dot(up);
        let mut left: Vec<usize> = (0..face.len()).collect();
        let mut triangles = Vec::with_capacity(face.len() - 2);
        while left.len() > 3 {
            let count = left.len();
            let corners = |at: usize| [(at + count - 1) % count, at, (at + 1) % count];
            let is_ear = |at: usize| {
                let [a, b, c] = corners(at).map(|at| left[at]);
                turn(a, b, c) > 0.0
                    && left.iter().all(|&p| {
                        [a, b, c].contains(&p)
                            || turn(a, b, p) < 0.0
                            || turn(b, c, p) < 0.0
                            || turn(c, a, p) < 0.0
                    })
            };
            // The one with the best shape. Long thin triangles look bad when they are lit.
            let quality = |at: usize| {
                let [a, b, c] = corners(at).map(|at| place(left[at]));
                let longest = a.distance(b).max(b.distance(c)).max(c.distance(a));
                (b - a).cross(c - a).length() / (longest * longest).max(1e-20)
            };
            let ears = (0..count).filter(|&at| is_ear(at));
            // A face that crosses itself may have none, but still has to be drawn.
            let ear = ears
                .max_by(|a, b| quality(*a).total_cmp(&quality(*b)))
                .unwrap_or(1);
            triangles.push(corners(ear).map(|at| left[at]));
            left.remove(ear);
        }
        triangles.push([left[0], left[1], left[2]]);
        triangles
    }

    /// What is drawn.
    fn mesh(&self) -> Mesh {
        let links = self.links();
        let areas: Vec<Vec3> = self.faces.iter().map(|face| self.area(face)).collect();
        let least = self.smooth.to_radians().cos();
        let mut mesh = Mesh::default();
        mesh.tiled = true;
        let mut known: HashMap<(u32, [i32; 3], u32), u32> = HashMap::new();
        for (index, face) in self.faces.iter().enumerate() {
            let own = areas[index].normalize_or_zero();
            let side = side_of(own);
            let vertices: Vec<u32> = (face.iter())
                .map(|&point| {
                    // Large faces count for more, so that they stay flat next to a round edge.
                    let near = links.around[point as usize].iter();
                    let near = near.map(|&face| areas[face as usize]);
                    let sum: Vec3 = (near)
                        .filter(|area| area.normalize_or_zero().dot(own) >= least - 1e-4)
                        .sum();
                    let normal = sum.normalize_or(own.normalize_or(Vec3::Y));
                    let key = (normal * 1e3).round().as_ivec3().to_array();
                    *known.entry((point, key, side)).or_insert_with(|| {
                        mesh.vertices.push(Vertex {
                            position: self.points[point as usize].to_array(),
                            normal: normal.to_array(),
                        });
                        mesh.uvs.push([side as f32, 0.0]);
                        mesh.vertices.len() as u32 - 1
                    })
                })
                .collect();
            for triangle in self.triangles(face) {
                mesh.indices.extend(triangle.map(|corner| vertices[corner]));
            }
        }
        mesh.with_lods()
    }
}

/// Closed lines, from where each point goes next.
fn loops(mut next: BTreeMap<u32, u32>) -> Option<Vec<Vec<u32>>> {
    let mut found = Vec::new();
    while let Some((start, mut at)) = next.pop_first() {
        let mut line = vec![start];
        while at != start {
            line.push(at);
            at = next.remove(&at)?;
        }
        found.push(line);
    }
    Some(found)
}

/// The side of a box that a face is most like, counted from 1: x, -x, y, -y, z and -z. All corners
/// of a face get their images from the same side, or they would be torn apart.
fn side_of(normal: Vec3) -> u32 {
    let sizes = normal.abs();
    let axis = match () {
        () if sizes.y > sizes.x.max(sizes.z) => 1,
        () if sizes.x > sizes.z => 0,
        () => 2,
    };
    axis * 2 + 1 + u32::from(normal[axis as usize] < 0.0)
}

/// The square that two triangles with a common edge make together.
fn joined(first: &[u32; 3], second: &[u32; 3]) -> Option<Vec<u32>> {
    let (a, b) = sides(first).find(|&(a, b)| sides(second).any(|side| side == (b, a)))?;
    let far = second
        .iter()
        .copied()
        .find(|point| *point != a && *point != b)?;
    let own = first
        .iter()
        .copied()
        .find(|point| *point != a && *point != b)?;
    (far != own).then(|| vec![a, far, b, own])
}

/// The moves of the points that are left.
fn kept(moves: &[Vec3], moved: &[Option<u32>]) -> Vec<Vec3> {
    let left = moves.iter().zip(moved).filter(|(_, to)| to.is_some());
    left.map(|(by, _)| *by).collect()
}

/// Where a corner goes to be 1 away from the lines on both sides of it. `inwards` points away from
/// those lines.
fn away_from(inwards: &[Vec3]) -> Vec3 {
    let sum: Vec3 = inwards.iter().sum();
    let length = sum.length_squared().max(0.1);
    // For two lines this is (a + b) / (1 + a·b).
    sum * (inwards.len() as f32 / length)
}

/// A bevel while it is made. Everything new is written as a point of the old mesh and how it
/// moves from there.
struct Bevel<'a> {
    solid: &'a Solid,
    /// The face that has an edge in this direction.
    directed: HashMap<(u32, u32), u32>,
    normals: Vec<Vec3>,
    segments: u32,
    edges: BTreeSet<Edge>,
    new: Solid,
    moves: Vec<Vec3>,
    /// What each corner of a face is replaced with.
    corners: HashMap<(u32, u32), Vec<u32>>,
    /// The new point on an edge that stays, by the old one and the other end.
    slides: HashMap<(u32, u32), u32>,
    /// The points across a new round edge, by its two ends.
    arcs: HashMap<Edge, Vec<u32>>,
}

/// A corner of a face, with the points before and after it.
type Corner = (u32, u32, u32);

impl Bevel<'_> {
    fn add(&mut self, point: u32, by: Vec3) -> u32 {
        self.new.points.push(self.solid.points[point as usize]);
        self.moves.push(by);
        self.moves.len() as u32 - 1
    }

    fn is_beveled(&self, a: u32, b: u32) -> bool {
        self.edges.contains(&edge(a, b))
    }

    /// The corners at a point in order, clockwise from outside. More than one list where separate
    /// surfaces touch.
    fn fans(&self, point: u32, faces: &[u32]) -> Vec<Vec<Corner>> {
        let corner = |face: u32| {
            let (before, after) =
                neighbours(&self.solid.faces[face as usize], point).expect("it is at this point");
            (face, before, after)
        };
        let mut left: BTreeSet<u32> = faces.iter().copied().collect();
        let mut fans = Vec::new();
        while let Some(&any) = left.first() {
            // On an open surface, starts at its border.
            let mut first = any;
            for _ in faces {
                match self.directed.get(&(point, corner(first).1)) {
                    Some(&before) if before != any && left.contains(&before) => first = before,
                    _ => break,
                }
            }
            let mut fan = Vec::new();
            let mut at = Some(first);
            while let Some(face) = at.filter(|face| left.remove(face)) {
                fan.push(corner(face));
                at = self.directed.get(&(corner(face).2, point)).copied();
            }
            fans.push(fan);
        }
        fans
    }

    /// Where the edge from a point to another one starts, after the bevel.
    fn slide(&mut self, point: u32, other: u32) -> u32 {
        if let Some(&known) = self.slides.get(&(point, other)) {
            return known;
        }
        let place = |point: u32| self.solid.points[point as usize];
        let along = (place(other) - place(point)).normalize_or_zero();
        let mut lengths = Vec::new();
        for face in [(point, other), (other, point)] {
            let Some(&face) = self.directed.get(&face) else {
                continue;
            };
            let corner = neighbours(&self.solid.faces[face as usize], point);
            let (before, after) = corner.expect("it is at this point");
            let across = if before == other { after } else { before };
            if self.is_beveled(point, across) {
                let edge = (place(across) - place(point)).normalize_or_zero();
                lengths.push(1.0 / edge.cross(along).length().max(0.2));
            }
        }
        let slide = match lengths.len() {
            0 => point,
            count => {
                let length = lengths.iter().sum::<f32>() / count as f32;
                self.add(point, along * length)
            }
        };
        self.slides.insert((point, other), slide);
        slide
    }

    /// Finds what the corners at a point become, and what closes the hole between them.
    fn go_around(&mut self, point: u32, fan: &[Corner], caps: &mut Vec<Vec<u32>>) {
        for &(face, before, after) in fan {
            let new = match [before, after].map(|other| self.is_beveled(point, other)) {
                [true, true] => {
                    let place = |point: u32| self.solid.points[point as usize];
                    let along = [place(point) - place(before), place(after) - place(point)];
                    let normal = self.normals[face as usize];
                    let inwards = along.map(|along| normal.cross(along).normalize_or_zero());
                    vec![self.add(point, away_from(&inwards))]
                }
                [true, false] => vec![self.slide(point, after)],
                [false, true] => vec![self.slide(point, before)],
                [false, false] => {
                    let mut both = vec![self.slide(point, before), self.slide(point, after)];
                    both.dedup();
                    both
                }
            };
            self.corners.insert((face, point), new);
        }
        let ends: Vec<u32> = (fan.iter())
            .flat_map(|&(face, ..)| self.corners[&(face, point)].clone())
            .collect();
        let unique: BTreeSet<u32> = ends.iter().copied().collect();
        let count = (fan.iter())
            .filter(|&&(_, _, after)| self.is_beveled(point, after))
            .count();
        // Two round edges that meet in a line share their points there.
        let is_line = unique.len() == 2;
        let mut ring = Vec::new();
        for (index, &(face, _, after)) in fan.iter().enumerate() {
            let own = self.corners[&(face, point)].clone();
            ring.extend(&own);
            if self.is_beveled(point, after) {
                let (next, ..) = fan[(index + 1) % fan.len()];
                let to = self.corners[&(next, point)][0];
                let from = own[own.len() - 1];
                let arc = self.make_arc(point, after, [face, next], [from, to], is_line);
                ring.extend(&arc[1..arc.len() - 1]);
            }
        }
        ring.dedup();
        if ring.len() > 1 && ring.first() == ring.last() {
            ring.pop();
        }
        if is_line {
            // The one face at the end of a round edge gets its points.
            if let [face] = (fan.iter())
                .map(|&(face, ..)| face)
                .filter(|&face| self.corners[&(face, point)].len() == 2)
                .collect::<Vec<_>>()[..]
                && count == 1
            {
                let ends = self.corners[&(face, point)].clone();
                let arc = self.arc(ends[0], ends[1]);
                self.corners.insert((face, point), arc);
            }
            return;
        }
        if unique.len() < 3 {
            return;
        }
        // The other way around than the faces outside of it.
        ring.reverse();
        let all_round = fan.iter().all(|&(_, before, after)| {
            self.is_beveled(point, before) && self.is_beveled(point, after)
        });
        if self.segments > 1 && all_round {
            self.round_cap(point, fan, &ring, caps);
            return;
        }
        // The old point stays where edges between two bevels start from it. Each bevel has a hole
        // of its own then.
        match ring.iter().position(|&corner| corner == point) {
            Some(at) => {
                ring.rotate_left(at);
                let holes = ring[1..].split(|&corner| corner == point);
                let holes = holes.filter(|hole| hole.len() > 1);
                caps.extend(holes.map(|hole| [&[point], hole].concat()));
            }
            None => caps.push(ring),
        }
    }

    /// The points across a new edge, on a part of a circle that touches both faces.
    fn make_arc(
        &mut self,
        point: u32,
        other: u32,
        faces: [u32; 2],
        [from, to]: [u32; 2],
        is_line: bool,
    ) -> Vec<u32> {
        if self.arcs.contains_key(&edge(from, to)) {
            return self.arc(from, to);
        }
        let [a, b] = [from, to].map(|end| self.moves[end as usize]);
        let place = |point: u32| self.solid.points[point as usize];
        let along = (place(other) - place(point)).normalize_or_zero();
        // Where the old edge was, between the two ends.
        let corner = if is_line {
            Vec3::ZERO
        } else {
            along * (a + b).dot(along) / 2.0
        };
        let cosine = self.normals[faces[0] as usize].dot(self.normals[faces[1] as usize]);
        let weight = ((1.0 + cosine) / 2.0).max(0.0).sqrt();
        let mut arc = vec![from];
        for step in 1..self.segments {
            let t = step as f32 / self.segments as f32;
            let parts = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t) * weight, t * t];
            let sum = a * parts[0] + corner * parts[1] + b * parts[2];
            arc.push(self.add(point, sum / parts.iter().sum::<f32>()));
        }
        arc.push(to);
        self.arcs.insert(edge(from, to), arc.clone());
        arc
    }

    /// The points between two ends that `make_arc` was called with.
    fn arc(&self, from: u32, to: u32) -> Vec<u32> {
        let known = &self.arcs[&edge(from, to)];
        if known[0] == from {
            known.clone()
        } else {
            known.iter().rev().copied().collect()
        }
    }

    /// Closes the hole where round edges meet with a part of a ball.
    fn round_cap(&mut self, point: u32, fan: &[Corner], ring: &[u32], caps: &mut Vec<Vec<u32>>) {
        let count = fan.len() as f32;
        // The radius of a ball that touches both faces 1 away from their edge.
        let radius = (fan.iter().enumerate())
            .map(|(index, &(face, before, after))| {
                let next = self.normals[fan[(index + 1) % fan.len()].0 as usize];
                let normal = self.normals[face as usize];
                let half = normal.angle_between(next) / 2.0;
                let place = |point: u32| self.solid.points[point as usize];
                let inward = normal.cross(place(after) - place(point));
                let inward = if before == after { Vec3::ZERO } else { inward };
                -inward.dot(next).signum() / half.tan().max(0.05)
            })
            .sum::<f32>()
            / count;
        let ball = (fan.iter())
            .map(|&(face, ..)| {
                let place = self.moves[self.corners[&(face, point)][0] as usize];
                place - self.normals[face as usize] * radius
            })
            .sum::<Vec3>()
            / count;
        let moves: Vec<Vec3> = ring.iter().map(|&p| self.moves[p as usize]).collect();
        let middle = moves.iter().sum::<Vec3>() / moves.len() as f32;
        let average = moves.iter().map(|by| by.distance(ball)).sum::<f32>() / moves.len() as f32;
        let on_ball =
            |flat: Vec3, distance: f32| ball + (flat - ball).normalize_or_zero() * distance;
        let steps = self.segments.div_ceil(2);
        let mut outer = ring.to_vec();
        for step in 1..steps {
            let part = step as f32 / steps as f32;
            let inner: Vec<u32> = (moves.iter())
                .map(|&by| {
                    let distance = by.distance(ball) * (1.0 - part) + average * part;
                    self.add(point, on_ball(by.lerp(middle, part), distance))
                })
                .collect();
            for index in 0..ring.len() {
                let next = (index + 1) % ring.len();
                caps.push(vec![outer[index], outer[next], inner[next], inner[index]]);
            }
            outer = inner;
        }
        let center = self.add(point, on_ball(middle, average));
        caps.extend(sides(&outer).map(|(a, b)| vec![a, b, center]));
    }
}

/// How large all the earlier versions of meshes together may be, in points. Each takes about half a
/// kilobyte.
pub const MOST_POINTS: usize = 1_000_000;

/// What the editor and the renderer need to know about a mesh. Found out once, when it is needed.
struct Known {
    solid: Solid,
    links: OnceLock<Links>,
    drawn: OnceLock<Drawn>,
}

pub struct Drawn {
    pub mesh: Arc<Mesh>,
    pub corners: [Vec3; 2],
    pub outer_points: Vec<Vec3>,
    /// The face that each triangle is a part of.
    pub faces: Vec<u32>,
}

/// A mesh that never changes, so that a scene can be copied for undo without copying it.
#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "Written", into = "Written")]
pub struct SharedSolid(Arc<Known>);

impl SharedSolid {
    pub fn new(solid: Solid) -> Self {
        Self(Arc::new(Known {
            solid,
            links: OnceLock::new(),
            drawn: OnceLock::new(),
        }))
    }

    /// True if it is the same one, not only one that looks the same.
    pub fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn links(&self) -> &Links {
        self.0.links.get_or_init(|| self.0.solid.links())
    }

    pub fn drawn(&self) -> &Drawn {
        self.0.drawn.get_or_init(|| {
            let mesh = self.mesh();
            Drawn {
                // A mesh without faces has no corners.
                corners: match mesh.vertices.is_empty() {
                    true => [Vec3::ZERO; 2],
                    false => mesh.corners(),
                },
                faces: (self.faces.iter().enumerate())
                    .flat_map(|(index, face)| vec![index as u32; face.len() - 2])
                    .collect(),
                outer_points: crate::document::outer_points(mesh.vertices.iter()),
                mesh: Arc::new(mesh),
            }
        })
    }
}

impl std::ops::Deref for SharedSolid {
    type Target = Solid;

    fn deref(&self) -> &Solid {
        &self.0.solid
    }
}

impl PartialEq for SharedSolid {
    fn eq(&self, other: &Self) -> bool {
        self.is(other) || self.0.solid == other.0.solid
    }
}

impl std::fmt::Debug for SharedSolid {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.0.solid.fmt(f)
    }
}

/// How a mesh is written to a file: `"0 0 0, 1 0 0"`. As lists, every number would get a line.
#[derive(Clone, Serialize, Deserialize)]
struct Written {
    points: String,
    faces: String,
    #[serde(default = "usual_smooth")]
    smooth: f32,
}

fn usual_smooth() -> f32 {
    SMOOTH
}

fn write_rows<N: ToString>(rows: impl Iterator<Item = Vec<N>>) -> String {
    let row = |row: Vec<N>| {
        let numbers: Vec<_> = row.iter().map(N::to_string).collect();
        numbers.join(" ")
    };
    rows.map(row).collect::<Vec<_>>().join(", ")
}

fn read_rows<N: std::str::FromStr>(text: &str) -> Result<Vec<Vec<N>>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let number = |word: &str| word.parse().map_err(|_| format!("not a number: {word:?}"));
    let row = |row: &str| row.split_whitespace().map(number).collect();
    text.split(',').map(row).collect()
}

impl From<SharedSolid> for Written {
    fn from(solid: SharedSolid) -> Self {
        Self {
            points: write_rows(solid.points.iter().map(|point| point.to_array().to_vec())),
            faces: write_rows(solid.faces.iter().cloned()),
            smooth: solid.smooth,
        }
    }
}

impl TryFrom<Written> for SharedSolid {
    type Error = String;

    fn try_from(written: Written) -> Result<Self, String> {
        let point = |row: Vec<f32>| match row[..] {
            [x, y, z] => Ok(Vec3::new(x, y, z)),
            _ => Err("a point of a mesh needs three numbers".to_string()),
        };
        let points = read_rows(&written.points)?.into_iter().map(point);
        let solid = Solid {
            points: points.collect::<Result<_, _>>()?,
            faces: read_rows(&written.faces)?,
            smooth: written.smooth,
        };
        solid.check().map(Self::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh;

    fn cube() -> Solid {
        Solid::from_mesh(&mesh::cube())
    }

    fn face_towards(solid: &Solid, direction: Vec3) -> u32 {
        let faces = 0..solid.faces.len() as u32;
        let along = |face: &u32| solid.normal(*face).dot(direction);
        faces.max_by(|a, b| along(a).total_cmp(&along(b))).unwrap()
    }

    /// The space inside, which is only right if every face looks outwards.
    fn volume(solid: &Solid) -> f32 {
        let place = |point: u32| solid.points[point as usize];
        let faces = solid.faces.iter().flat_map(|face| {
            let triangles = solid.triangles(face).into_iter();
            triangles.map(move |corners| corners.map(|corner| place(face[corner])))
        });
        faces.map(|[a, b, c]| a.dot(b.cross(c)) / 6.0).sum()
    }

    /// Every edge has a face on both sides, which go around it in opposite directions.
    fn assert_closed(solid: &Solid) {
        let mut directed = BTreeSet::new();
        for side in solid.faces.iter().flat_map(|face| sides(face)) {
            assert!(directed.insert(side), "two faces have {side:?}");
        }
        for &(a, b) in &directed {
            assert!(directed.contains(&(b, a)), "there is a hole at {a} {b}");
        }
        assert!(solid.clone().check().is_ok());
    }

    #[test]
    fn shapes_become_closed_meshes_with_squares() {
        let solid = cube();
        assert_eq!((solid.points.len(), solid.faces.len()), (8, 6));
        for shape in [mesh::cube(), mesh::sphere(12), mesh::torus(16, 0.3)] {
            assert_closed(&Solid::from_mesh(&shape));
        }
        // Open at both ends.
        let post = Solid::from_mesh(&mesh::post(12));
        let all = (0..post.points.len() as u32).collect();
        let (post, ends) = post.fill(&all).unwrap();
        assert_eq!(ends.len(), 2);
        assert_closed(&post);
        assert!(volume(&post) > 2.9);
    }

    #[test]
    fn symmetrizing_mirrors_one_half() {
        // Cut in the middle, the same shape.
        let halved = cube().symmetrize(0);
        assert_closed(&halved);
        assert_eq!((halved.points.len(), halved.faces.len()), (12, 10));
        assert!((volume(&halved) - volume(&cube())).abs() < 1e-4);
        // A change on the kept side appears on the other.
        let right = face_towards(&cube(), Vec3::X);
        let longer = cube().extrude(&BTreeSet::from([right])).unwrap().at(1.0);
        let both = longer.symmetrize(0);
        assert_closed(&both);
        assert!((volume(&both) - volume(&cube()) * 3.0).abs() < 1e-3);
        // A shape on one side gets a second one, also from the negative side.
        for side in [2.0, -2.0] {
            let away = cube().scaled(Vec3::ONE);
            let points = (0..away.points.len() as u32).collect();
            let away = away.moved(&points, Mat4::from_translation(Vec3::Y * side));
            let two = away.symmetrize(1);
            assert_closed(&two);
            assert!((volume(&two) - volume(&cube()) * 2.0).abs() < 1e-3);
        }
    }

    #[test]
    fn smooth_subdivision_rounds_and_stays_closed() {
        let round = cube().subdivide_smooth();
        assert_closed(&round);
        assert_eq!((round.points.len(), round.faces.len()), (26, 24));
        assert!(volume(&round) < volume(&cube()) && volume(&round) > volume(&cube()) * 0.4);
        // The border of an open surface stays a border.
        let open = cube().without(&BTreeSet::from([0])).subdivide_smooth();
        assert_eq!(open.faces.len(), 20);
        let links = open.links();
        assert_eq!(links.edges.values().filter(|f| f.len() == 1).count(), 8);
    }

    #[test]
    fn a_bridge_joins_two_faces_or_two_holes() {
        let mut two = cube();
        let other = cube();
        let first = two.points.len() as u32;
        two.points
            .extend(other.points.iter().map(|&p| p + Vec3::Y * 3.0));
        two.faces.extend(
            (other.faces.iter()).map(|face| face.iter().map(|&p| p + first).collect::<Vec<_>>()),
        );
        let top = face_towards(&cube(), Vec3::Y);
        let bottom = face_towards(&cube(), Vec3::NEG_Y) + cube().faces.len() as u32;
        let ends = BTreeSet::from([top, bottom]);
        let (joined, new) = two.bridge(&ends, &BTreeSet::new()).unwrap();
        assert_closed(&joined);
        assert_eq!(new.len(), 4);
        // Three times as high as it is wide, with two cubes and the piece between them.
        let height = 3.0 + cube_size();
        assert!((volume(&joined) - cube_size().powi(2) * height).abs() < 1e-3);
        // The same from the edges around the holes.
        let open = two.without(&ends);
        let links = open.links();
        let around = (links.edges.iter())
            .filter(|(_, faces)| faces.len() == 1)
            .map(|(edge, _)| *edge)
            .collect();
        let (joined, _) = open.bridge(&BTreeSet::new(), &around).unwrap();
        assert_closed(&joined);
        let touching = BTreeSet::from([0, 1]);
        assert!(cube().bridge(&touching, &BTreeSet::new()).is_err());
    }

    fn cube_size() -> f32 {
        let xs = cube().points.iter().map(|p| p.x).collect::<Vec<_>>();
        xs.iter().copied().fold(f32::MIN, f32::max) - xs.iter().copied().fold(f32::MAX, f32::min)
    }

    #[test]
    fn an_extruded_face_makes_the_shape_longer() {
        let solid = cube();
        let top = BTreeSet::from([face_towards(&solid, Vec3::Y)]);
        let longer = solid.extrude(&top).unwrap().at(0.5);
        assert_closed(&longer);
        assert_eq!(longer.faces.len(), 10);
        assert!((volume(&longer) - 1.5).abs() < 1e-5);
        // Everything grows in every direction.
        let all = (0..6).collect();
        let larger = solid.extrude(&all).unwrap().at(0.1);
        assert_closed(&larger);
        assert!(volume(&larger) > 1.2 && larger.faces.len() == 6);
    }

    #[test]
    fn a_border_can_be_extruded() {
        let plane = Solid::from_mesh(&mesh::plane());
        let edges: BTreeSet<Edge> = plane.links().edges.into_keys().take(1).collect();
        let change = plane.extrude_edges(&edges).unwrap();
        let larger = change.at(1.0);
        let size: f32 = larger
            .faces
            .iter()
            .map(|face| larger.area(face).y / 2.0)
            .sum();
        assert!(larger.faces.len() == 2 && (size - 2.0).abs() < 1e-5);
        assert!(
            cube()
                .extrude_edges(&cube().links().edges.into_keys().collect())
                .is_err()
        );
    }

    #[test]
    fn an_inset_face_stays_flat() {
        let solid = cube();
        let top = BTreeSet::from([face_towards(&solid, Vec3::Y)]);
        let change = solid.inset(&top).unwrap();
        let inset = change.at(0.2);
        assert_closed(&inset);
        assert!((volume(&inset) - 1.0).abs() < 1e-5);
        let area = inset.area(&inset.faces[*top.first().unwrap() as usize]).y / 2.0;
        assert!((area - 0.36).abs() < 1e-5);
        assert!((change.limit - 0.5).abs() < 0.01);
    }

    #[test]
    fn bevels_are_closed_and_have_the_right_size() {
        let solid = cube();
        let all: BTreeSet<Edge> = solid.links().edges.into_keys().collect();
        let top = &solid.faces[face_towards(&solid, Vec3::Y) as usize];
        let around: BTreeSet<Edge> = sides(top).map(|(a, b)| edge(a, b)).collect();
        let one: BTreeSet<Edge> = around.iter().take(1).copied().collect();
        let two: BTreeSet<Edge> = {
            let point = around.first().unwrap()[0];
            around
                .iter()
                .filter(|edge| edge.contains(&point))
                .copied()
                .collect()
        };
        for edges in [&one, &two, &around, &all] {
            for segments in [1, 2, 3, 6] {
                let change = solid.bevel(edges, segments).unwrap();
                assert!((change.limit - 0.5).abs() < 0.01 || change.limit > 0.9);
                let bevel = change.at(0.2);
                assert_closed(&bevel);
                assert!(volume(&bevel) < 1.0 && volume(&bevel) > 0.75);
            }
        }
        // A corner of the cube is cut off by 0.2 on both sides, along the whole edge.
        assert!((volume(&solid.bevel(&one, 1).unwrap().at(0.2)) - 0.98).abs() < 1e-5);
        // Round edges and corners: the size of a box with a ball rolled around it.
        let (r, side) = (0.2_f32, 0.6_f32);
        let round = side.powi(3)
            + 6.0 * side * side * r
            + 3.0 * std::f32::consts::PI * r * r * side
            + 4.0 / 3.0 * std::f32::consts::PI * r.powi(3);
        let bevel = solid.bevel(&all, 16).unwrap().at(r);
        assert!((volume(&bevel) - round).abs() < 2e-3);
    }

    #[test]
    fn bevels_work_where_many_edges_meet() {
        for solid in [
            Solid::from_mesh(&mesh::sphere(6)),
            Solid::from_mesh(&mesh::torus(8, 0.4)),
        ] {
            let edges: Vec<Edge> = solid.links().edges.into_keys().collect();
            for step in [1, 2, 3, 7, edges.len()] {
                for segments in [1, 3] {
                    let some = edges.iter().copied().step_by(step).collect();
                    assert_closed(&solid.bevel(&some, segments).unwrap().at(0.01));
                }
            }
        }
        let plane = Solid::from_mesh(&mesh::plane());
        assert!(
            plane
                .bevel(&plane.links().edges.into_keys().collect(), 1)
                .is_err()
        );
        let (plane, lines) = plane.cut(plane.links().edges.into_keys().next().unwrap(), 0.5, 1);
        let beveled = plane.bevel(&lines, 2).unwrap().at(0.1);
        assert!(beveled.faces.len() == 4 && beveled.check().is_ok());
    }

    #[test]
    fn a_cut_goes_all_the_way_around() {
        let solid = cube();
        let links = solid.links();
        for &start in links.edges.keys() {
            assert!(solid.ring(start, &links).1);
            let (cut, line) = solid.cut(start, 0.25, 1);
            assert_closed(&cut);
            assert_eq!((cut.faces.len(), line.len()), (10, 4));
            assert!((volume(&cut) - 1.0).abs() < 1e-5);
            assert_eq!(cut.loop_of(*line.first().unwrap(), &cut.links()), line);
            let (cuts, _) = solid.cut(start, 0.5, 3);
            assert_closed(&cuts);
            assert_eq!(cuts.faces.len(), 18);
        }
        // It ends at faces that aren't squares, which get another corner.
        let ball = Solid::from_mesh(&mesh::sphere(6));
        for &start in ball.links().edges.keys() {
            assert_closed(&ball.cut(start, 0.3, 2).0);
        }
    }

    #[test]
    fn smaller_tools_keep_the_mesh_closed() {
        let solid = cube();
        let top = BTreeSet::from([face_towards(&solid, Vec3::Y)]);
        let (finer, new) = solid.subdivide(&top);
        assert_closed(&finer);
        assert_eq!((finer.faces.len(), new.len()), (9, 4));

        let corners = &solid.faces[*top.first().unwrap() as usize];
        let (split, line) = solid
            .connect(&BTreeSet::from([corners[0], corners[2]]))
            .unwrap();
        assert_closed(&split);
        assert_eq!(split.faces.len(), 7);
        let whole = split.dissolve(&line).unwrap();
        assert_closed(&whole);
        assert_eq!((whole.points.len(), whole.faces.len()), (8, 6));

        // A cut that is taken away again leaves nothing behind.
        let (cut, line) = solid.cut(*solid.links().edges.keys().next().unwrap(), 0.5, 1);
        let whole = cut.dissolve(&line).unwrap();
        assert_closed(&whole);
        assert_eq!((whole.points.len(), whole.faces.len()), (8, 6));

        let (merged, point) = solid.merge(&corners.iter().copied().collect()).unwrap();
        assert_closed(&merged);
        assert!((volume(&merged) - 1.0 / 3.0).abs() < 1e-5);
        assert_eq!(merged.points[point.unwrap() as usize], Vec3::Y * 0.5);

        let open = solid.without(&top);
        let (filled, _) = open.fill(&(0..8).collect()).unwrap();
        assert_closed(&filled);
        assert!((volume(&filled) - 1.0).abs() < 1e-5);
        assert!((volume(&solid.flip(&(0..6).collect())) + 1.0).abs() < 1e-5);
    }

    #[test]
    fn faces_with_dents_are_drawn_right() {
        // An L, whose first corner can't see all others.
        let places = [[0, 0], [2, 0], [2, 1], [1, 1], [1, 2], [0, 2]];
        for first in 0..6 {
            let solid = Solid {
                points: (places
                    .iter()
                    .map(|&[x, y]| Vec3::new(x as f32, y as f32, 0.0)))
                .collect(),
                faces: vec![(0..6).map(|corner| (corner + first) % 6).collect()],
                smooth: SMOOTH,
            };
            let mesh = solid.mesh();
            let area: f32 = (mesh.indices.as_chunks::<3>().0.iter())
                .map(|triangle| {
                    let place = |i: usize| Vec3::from(mesh.vertices[triangle[i] as usize].position);
                    let size = (place(1) - place(0)).cross(place(2) - place(0)).z / 2.0;
                    assert!(size > 0.0);
                    size
                })
                .sum();
            assert_eq!(area, 3.0);
        }
    }

    #[test]
    fn only_round_surfaces_look_round() {
        // Each corner of a cube has a normal for each of its faces.
        assert_eq!(cube().mesh().vertices.len(), 24);
        let ball = Solid::from_mesh(&mesh::sphere(16));
        // Points can be there again for images, which come from the six sides of a box.
        let mut corners: Vec<_> = (ball.mesh().vertices.iter())
            .map(|vertex| [vertex.position, vertex.normal].map(|v| v.map(f32::to_bits)))
            .collect();
        corners.sort();
        corners.dedup();
        assert_eq!(corners.len(), ball.points.len());
        assert_eq!(cube().without(&(0..6).collect()).mesh().vertices.len(), 0);
    }

    #[test]
    fn meshes_survive_a_file_and_broken_ones_are_refused() {
        let solid = cube().bevel(&cube().links().edges.into_keys().collect(), 2);
        let solid = SharedSolid::new(solid.unwrap().at(0.123));
        let text = serde_json::to_string(&solid).unwrap();
        assert_eq!(serde_json::from_str::<SharedSolid>(&text).unwrap(), solid);
        for broken in [
            r#"{"points": "0 0 0, 1 0 0, 0 1 0", "faces": "0 1 3"}"#,
            r#"{"points": "0 0 0, 1 0 0, 0 1 0", "faces": "0 1 1"}"#,
            r#"{"points": "0 0 0, 1 0 0, 0 1 0", "faces": "0 1"}"#,
            r#"{"points": "0 0, 1 0, 0 1", "faces": "0 1 2"}"#,
            r#"{"points": "0 0 inf, 1 0 0, 0 1 0", "faces": "0 1 2"}"#,
        ] {
            assert!(
                serde_json::from_str::<SharedSolid>(broken).is_err(),
                "{broken}"
            );
        }
    }

    #[test]
    fn dissolving_leaves_no_holes() {
        let cube = cube();
        let top = face_towards(&cube, Vec3::Y);
        let inset = cube.inset(&BTreeSet::from([top])).unwrap().at(0.2);
        let inner = &inset.faces[top as usize];
        // The short edges between the old and the new corners.
        let all: BTreeSet<Edge> = inset.links().edges.keys().copied().collect();
        let short = |edge: &&Edge| inner.contains(&edge[0]) != inner.contains(&edge[1]);
        let short: BTreeSet<Edge> = all.iter().filter(short).copied().collect();
        assert_eq!(short.len(), 4);
        for edges in [short, all] {
            let solid = inset.dissolve(&edges).unwrap();
            assert_closed(&solid);
            assert!((volume(&solid) - 1.0).abs() < 1e-4 || solid.faces.len() == 2);
        }
    }

    #[test]
    fn a_face_can_be_pinched_together() {
        let solid = Solid {
            points: (0..6)
                .map(|i| Vec3::new((i as f32).cos(), 0.0, -(i as f32).sin()))
                .collect(),
            faces: vec![(0..6).collect()],
            smooth: SMOOTH,
        };
        let (solid, point) = solid.merge(&BTreeSet::from([0, 3])).unwrap();
        assert!(point.is_some() && solid.points.len() == 5);
        assert_eq!(solid.faces.iter().map(Vec::len).collect::<Vec<_>>(), [3, 3]);
    }

    #[test]
    fn a_bevel_leaves_out_edges_that_are_unclear() {
        let mut solid = cube();
        // A flap at one edge of the cube, which has three faces then.
        let [a, b] = edge(solid.faces[0][0], solid.faces[0][1]);
        solid.points.push(Vec3::splat(3.0));
        solid.faces.push(vec![a, b, 8]);
        let links = solid.links();
        let all: BTreeSet<Edge> = links.edges.keys().copied().collect();
        let faces = solid.bevel(&all, 3).unwrap().at(0.1).faces.len();
        assert!(faces > solid.faces.len());
        assert!(solid.bevel(&BTreeSet::from([[a, b]]), 1).is_err());
    }
}
