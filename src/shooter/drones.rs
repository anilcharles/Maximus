//! The kinds of enemy drone: how tough each is, how it flies and how it shoots.

use glam::Vec3;

/// How a kind of drone behaves. The order is that of docs/drones.py.
pub struct Kind {
    /// Shots from the pistol before it falls.
    pub hits: u32,
    /// How big it is to aim at.
    pub radius: f32,
    /// How fast it closes in and circles.
    pub speed: f32,
    /// How far from the player it stays. At 0 it flies into the player.
    pub keeps: f32,
    /// How far above the ground it flies.
    pub high: f32,
    /// What one of its bullets takes, or what it takes by flying into the player.
    pub damage: f32,
    /// How fast its bullets are.
    pub bullet: f32,
    /// The least and most seconds between its shots.
    pub waits: [f32; 2],
}

const fn kind(numbers: [f32; 9]) -> Kind {
    let [
        hits,
        radius,
        speed,
        keeps,
        high,
        damage,
        bullet,
        least,
        most,
    ] = numbers;
    Kind {
        hits: hits as u32,
        radius,
        speed,
        keeps,
        high,
        damage,
        bullet,
        waits: [least, most],
    }
}

/// A quick scout, a heavy gunship, a far-off sniper and a mine.
pub const KINDS: [Kind; 4] = [
    kind([2.0, 0.45, 1.5, 7.0, 1.7, 5.0, 17.0, 1.1, 1.8]),
    kind([6.0, 0.75, 0.6, 10.0, 2.4, 7.0, 13.0, 2.4, 3.2]),
    kind([3.0, 0.55, 0.7, 17.0, 3.2, 16.0, 32.0, 3.8, 5.0]),
    kind([1.0, 0.42, 1.25, 0.0, 1.2, 22.0, 0.0, 0.0, 0.0]),
];

/// Where the guns and rotors of a kind are, from the middle of the drone, which looks along +z.
#[derive(Clone, Default, serde::Deserialize)]
pub struct Parts {
    pub muzzles: Vec<[f32; 3]>,
    pub rotors: Vec<[f32; 3]>,
}

impl Parts {
    /// Where bullets come out. A drone without a model for it shoots from its front.
    pub fn muzzles(&self) -> Vec<Vec3> {
        if self.muzzles.is_empty() {
            return vec![Vec3::Z * 0.5];
        }
        self.muzzles.iter().copied().map(Vec3::from).collect()
    }
}
