//! How far each effect is turned up, for the frame budget experiment (bench.rs, `--budget`).
//! The engine otherwise uses the values that these start with.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// The width of the sun's shadow maps. Read when a renderer is made, and in every frame after that.
static SHADOWS: AtomicU32 = AtomicU32::new(2048);
/// How many light probes are lit in a frame, of at most 512.
static PROBES: AtomicU32 = AtomicU32::new(128);
/// How many times larger than usual the errors of simpler meshes may be.
static COARSENESS: AtomicU32 = AtomicU32::new(1);

pub fn shadows() -> u32 {
    SHADOWS.load(Relaxed)
}

pub fn probes() -> u32 {
    PROBES.load(Relaxed)
}

pub fn coarseness() -> f32 {
    COARSENESS.load(Relaxed) as f32
}

pub fn set_shadows(size: u32) {
    SHADOWS.store(size, Relaxed);
}

pub fn set(probes: u32, coarseness: u32) {
    PROBES.store(probes, Relaxed);
    COARSENESS.store(coarseness, Relaxed);
}
