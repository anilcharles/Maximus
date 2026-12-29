//! Vertex data for the built-in shapes.

use std::f32::consts::{PI, TAU};

use bytemuck::{Pod, Zeroable};
use glam::{Quat, Vec3, vec3};

use crate::random::Random;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

#[derive(Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// Drawn from behind as well, for thin things such as leaves.
    pub two_sided: bool,
}

impl Mesh {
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
                let (sin, cos) = (side as f32 / sides as f32 * TAU).sin_cos();
                let out = u * cos + v * sin;
                self.vertex(center + out * radius, out);
            }
        }
        self.grid(first, 1, sides);
    }

    /// The center and radius of a ball around the mesh.
    pub fn bounds(&self) -> (Vec3, f32) {
        let points = || self.vertices.iter().map(|v| Vec3::from(v.position));
        let low = points().fold(Vec3::INFINITY, Vec3::min);
        let high = points().fold(Vec3::NEG_INFINITY, Vec3::max);
        let center = (low + high) / 2.0;
        let radius = points().map(|p| p.distance(center)).fold(0.0, f32::max);
        (center, radius)
    }
}

/// A cube with sides of length 1.
pub fn cube() -> Mesh {
    let mut mesh = Mesh::default();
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
    let mut mesh = Mesh::default();
    mesh.quad(Vec3::ZERO, Vec3::Y, 0.5);
    mesh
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
            let position = point(r, c);
            // The surface direction from its neighbours, or straight out at the poles.
            let r = r.clamp(0.01, rings as f32 - 0.01);
            let down = point(r + 0.01, c) - point(r - 0.01, c);
            let along = point(r, c + 0.01) - point(r, c - 0.01);
            let normal = down.cross(along).normalize_or(position.normalize());
            mesh.vertex(position, normal);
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
        let (sin, cos) = (ring as f32 / rings as f32 * TAU).sin_cos();
        let out = vec3(cos, 0.0, sin);
        for side in 0..=sides {
            let (side_sin, side_cos) = (side as f32 / sides as f32 * TAU).sin_cos();
            let normal = out * side_cos + Vec3::Y * side_sin;
            mesh.vertex(out + normal * thickness, normal);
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

/// The trunk and branches of a tree about 6 high, and a crown of loose leaves.
pub fn tree(random: &mut Random, leaves: u32) -> (Mesh, Mesh) {
    let mut wood = Mesh::default();
    let mut crown = Mesh {
        two_sided: true,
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
    mesh.indices.extend([a, b, c, a, c, d]);
}

/// Blades of grass around the origin, up to about 0.4 high.
pub fn grass(random: &mut Random, blades: u32) -> Mesh {
    let mut mesh = Mesh {
        two_sided: true,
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
        mesh.indices.extend([a, b, c]);
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
