//! The rules of the shooter, apart from anything that is drawn.

use glam::{Vec2, Vec3, vec2};

pub const HEALTH: f32 = 100.0;
/// Shots before the pistol has to be loaded again.
pub const MAGAZINE: u32 = 12;
pub const DRONE_HITS: u32 = 3;

/// Something round that can't be walked or shot through: a trunk or a rock.
#[derive(Clone, Copy)]
pub struct Block {
    pub at: Vec2,
    pub radius: f32,
}

/// How high the ground is. Must match `height` in docs/forest.py.
pub fn height(x: f32, z: f32) -> f32 {
    let rough = 0.10 * (x * 0.9 + 1.0).sin() * (z * 0.7).cos() + 0.05 * (x * 2.1 - z * 1.7).sin();
    rough + 0.012 * (-z - 8.0).max(0.0).powf(1.3) + 0.01 * (x.abs() - 4.0).max(0.0)
}

/// Where a walker of `radius` ends up: pushed out of what is in the way, and kept in the arena.
pub fn step(to: Vec2, radius: f32, arena: f32, blocks: &[Block]) -> Vec2 {
    let mut at = to;
    // Twice, so that being pushed out of one doesn't leave the walker in its neighbour.
    for _ in 0..2 {
        for block in blocks {
            let away = at - block.at;
            let least = block.radius + radius;
            if away.length_squared() < least * least {
                at = block.at + away.try_normalize().unwrap_or(vec2(0.0, 1.0)) * least;
            }
        }
    }
    at.clamp_length_max(arena)
}

/// How far along a ray from `from` it enters the ball, if it does.
pub fn hits_ball(from: Vec3, direction: Vec3, center: Vec3, radius: f32) -> Option<f32> {
    let to = center - from;
    let along = to.dot(direction);
    let beside = to.length_squared() - along * along;
    let inside = radius * radius - beside;
    (inside >= 0.0 && along > 0.0).then(|| (along - inside.sqrt()).max(0.0))
}

/// How far along a ray it gets before a block is in the way. Blocks are upright and `tall`.
pub fn reaches(from: Vec3, direction: Vec3, tall: f32, blocks: &[Block]) -> f32 {
    let flat = vec2(direction.x, direction.z);
    let length = flat.length();
    if length < 1e-4 {
        return f32::INFINITY;
    }
    let (start, flat) = (vec2(from.x, from.z), flat / length);
    let mut nearest = f32::INFINITY;
    for block in blocks {
        let to = block.at - start;
        let along = to.dot(flat);
        let inside = block.radius * block.radius - (to.length_squared() - along * along);
        if inside < 0.0 || along <= 0.0 {
            continue;
        }
        let far = (along - inside.sqrt()).max(0.0) / length;
        let point = from + direction * far;
        // Low rocks can be shot over.
        let top = height(block.at.x, block.at.y) + tall.min(block.radius * 3.0);
        if point.y < top {
            nearest = nearest.min(far);
        }
    }
    nearest
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::vec3;

    const TREE: Block = Block {
        at: Vec2::ZERO,
        radius: 0.5,
    };

    #[test]
    fn trunks_and_the_edge_stop_a_walker() {
        let at = step(vec2(0.1, 0.0), 0.3, 24.0, &[TREE]);
        assert!(at.distance(TREE.at) >= 0.8 - 1e-4);
        assert!(step(vec2(100.0, 0.0), 0.3, 24.0, &[]).length() <= 24.0 + 1e-4);
    }

    #[test]
    fn a_trunk_hides_what_is_behind_it() {
        let from = vec3(-5.0, 1.0, 0.0);
        assert!((reaches(from, Vec3::X, 6.0, &[TREE]) - 4.5).abs() < 1e-4);
        assert_eq!(reaches(from, Vec3::Z, 6.0, &[TREE]), f32::INFINITY);
        let ball = hits_ball(from, Vec3::X, vec3(3.0, 1.0, 0.0), 0.5);
        assert!((ball.unwrap() - 7.5).abs() < 1e-4);
        assert_eq!(hits_ball(from, -Vec3::X, Vec3::ZERO, 0.5), None);
    }
}
