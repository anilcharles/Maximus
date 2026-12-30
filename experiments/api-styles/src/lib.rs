//! Plays the same small game in each style without a window, and measures how long a frame takes.

pub mod objects;

use std::time::Instant;

use maximus::prelude::*;

pub const FRAME: f32 = 1.0 / 60.0;

/// Where the enemies start: in rows, 20 meters and more in front of the player.
pub fn places(count: usize) -> impl Iterator<Item = Vec3> {
    let row = (count as f32).sqrt().ceil() as usize;
    (0..count).map(move |index| {
        let across = (index % row) as f32 - (row - 1) as f32 / 2.0;
        vec3(across * 1.5, 0.5, -20.0 - (index / row) as f32 * 1.5)
    })
}

/// A game in one of the styles.
pub trait Style {
    fn new(enemies: usize) -> Self;
    fn hold(&mut self, key: Key);
    fn frame(&mut self);
    /// How many enemies are left and how many bullets fly.
    fn result(&mut self) -> (usize, usize);
}

/// Plays 10 seconds: the player shoots all the time.
pub fn measure<S: Style>(name: &str) {
    for enemies in [10, 10_000] {
        let mut times = Vec::new();
        let mut result = (0, 0);
        for _ in 0..3 {
            let mut game = S::new(enemies);
            game.hold(Key::Space);
            for _ in 0..600 {
                let start = Instant::now();
                game.frame();
                times.push(start.elapsed().as_secs_f64() * 1000.0);
            }
            result = game.result();
        }
        times.sort_by(f64::total_cmp);
        let at = |part: f64| times[((times.len() - 1) as f64 * part) as usize];
        let average = times.iter().sum::<f64>() / times.len() as f64;
        println!(
            "{name:<10} {enemies:>6} enemies: average {average:.3} ms, middle {:.3} ms, slowest 1% {:.3} ms, \
             worst {:.3} ms | left {}, bullets {}",
            at(0.5),
            at(0.99),
            at(1.0),
            result.0,
            result.1,
        );
    }
}
