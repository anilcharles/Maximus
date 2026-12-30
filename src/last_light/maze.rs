//! A new maze for every game, on a grid of squares that are wall or way.

use glam::{Vec3, vec3};

use crate::random::Random;

pub const COLUMNS: usize = 15;
pub const ROWS: usize = 11;
/// The width of a square, in meters.
pub const SIZE: f32 = 2.0;

pub struct Maze {
    walls: [[bool; ROWS]; COLUMNS],
    pub start: Vec3,
    /// In the way out, which is a hole in the wall on the right.
    pub gate: Vec3,
    pub exit: Vec3,
    pub embers: Vec<Vec3>,
    pub shades: Vec<Vec3>,
}

/// The middle of a square on the floor.
pub fn middle(column: usize, row: usize) -> Vec3 {
    vec3(
        (column as f32 - (COLUMNS / 2) as f32) * SIZE,
        0.0,
        (row as f32 - (ROWS / 2) as f32) * SIZE,
    )
}

type Square = (usize, usize);

impl Maze {
    pub fn new(seed: u64) -> Self {
        let mut random = Random::new(seed);
        let mut walls = [[true; ROWS]; COLUMNS];
        // Rooms are the squares with two odd numbers. Digging from one to the next until none is
        // left reaches all of them.
        let mut path: Vec<Square> = vec![(1, 1)];
        walls[1][1] = false;
        while let Some(&(c, r)) = path.last() {
            let next: Vec<Square> = [(2, 0), (-2, 0), (0, 2), (0, -2)]
                .iter()
                .filter_map(|&(x, y)| {
                    let (c, r) = (c.checked_add_signed(x)?, r.checked_add_signed(y)?);
                    (c < COLUMNS && r < ROWS && walls[c][r]).then_some((c, r))
                })
                .collect();
            if next.is_empty() {
                path.pop();
                continue;
            }
            let (to_c, to_r) = next[random.below(next.len())];
            walls[(c + to_c) / 2][(r + to_r) / 2] = false;
            walls[to_c][to_r] = false;
            path.push((to_c, to_r));
        }
        // A few more openings, so that there is a way around the shades.
        for _ in 0..8 {
            let (c, r) = (1 + random.below(COLUMNS - 2), 1 + random.below(ROWS - 2));
            if (c + r) % 2 == 1 {
                walls[c][r] = false;
            }
        }
        let room = |random: &mut Random| (1 + 2 * random.below(7), 1 + 2 * random.below(5));
        let start = (1, 1 + 2 * random.below(5));
        let way_out = 1 + 2 * random.below(5);
        walls[COLUMNS - 1][way_out] = false;
        let steps = steps_from(&walls, start);
        let mut taken = vec![start, (COLUMNS - 2, way_out)];
        // At least so many steps of walking away, and so far in a straight line: shades go
        // through walls.
        let mut pick = |least: usize, away: f32, count: usize| -> Vec<Vec3> {
            let mut picked = Vec::new();
            while picked.len() < count {
                let (c, r) = room(&mut random);
                if !taken.contains(&(c, r))
                    && steps[c][r] >= least
                    && middle(c, r).distance(middle(start.0, start.1)) >= away
                {
                    taken.push((c, r));
                    picked.push(middle(c, r));
                }
            }
            picked
        };
        // The shades first: they have the fewest squares to choose from.
        let shades = pick(10, 10.0, 3);
        let embers = pick(2, 0.0, 5);
        let way_out = middle(COLUMNS - 1, way_out);
        Self {
            walls,
            start: middle(start.0, start.1),
            gate: way_out - Vec3::X * 0.8,
            exit: way_out + Vec3::X * 0.4,
            embers,
            shades,
        }
    }

    /// Whether a square is wall. Outside of the maze, none is.
    pub fn is_wall(&self, column: Option<usize>, row: Option<usize>) -> bool {
        match (column, row) {
            (Some(c), Some(r)) => c < COLUMNS && r < ROWS && self.walls[c][r],
            _ => false,
        }
    }
}

/// How many squares one walks from `start` to each. A wall can't be reached.
fn steps_from(walls: &[[bool; ROWS]; COLUMNS], start: Square) -> [[usize; ROWS]; COLUMNS] {
    let mut steps = [[0; ROWS]; COLUMNS];
    let mut queue = std::collections::VecDeque::from([start]);
    while let Some((c, r)) = queue.pop_front() {
        for (x, y) in [(c + 1, r), (c - 1, r), (c, r + 1), (c, r - 1)] {
            if x < COLUMNS - 1 && !walls[x][y] && steps[x][y] == 0 && (x, y) != start {
                steps[x][y] = steps[c][r] + 1;
                queue.push_back((x, y));
            }
        }
    }
    steps
}
