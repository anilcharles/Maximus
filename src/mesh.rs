//! Vertex data for the built-in shapes.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 3],
}

const ORANGE: [f32; 3] = [1.0, 0.195, 0.0];
const EARTH: [f32; 3] = [0.10, 0.085, 0.065];

/// Two counter-clockwise triangles facing `normal`, centered on `center`.
fn quad(center: Vec3, normal: Vec3, half_size: f32, color: [f32; 3]) -> [Vertex; 6] {
    let u = normal.any_orthonormal_vector() * half_size;
    let v = normal.cross(u);
    [-u - v, u - v, u + v, -u - v, u + v, -u + v].map(|offset| Vertex {
        position: (center + offset).to_array(),
        normal: normal.to_array(),
        color,
    })
}

/// A cube with sides of length 1.
pub fn cube() -> Vec<Vertex> {
    [
        Vec3::X,
        Vec3::NEG_X,
        Vec3::Y,
        Vec3::NEG_Y,
        Vec3::Z,
        Vec3::NEG_Z,
    ]
    .into_iter()
    .flat_map(|normal| quad(normal * 0.5, normal, 0.5, ORANGE))
    .collect()
}

/// A flat square of ground at height 0.
pub fn ground() -> Vec<Vertex> {
    quad(Vec3::ZERO, Vec3::Y, 100.0, EARTH).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangles_face_the_way_their_normals_point() {
        for triangle in cube().chunks(3).chain(ground().chunks(3)) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(triangle[i].position));
            let facing = (b - a).cross(c - a).normalize();
            assert!(facing.abs_diff_eq(Vec3::from(triangle[0].normal), 1e-5));
        }
    }
}
