// How high the highest thing is at each place around the camera, for weather.rs: what is below it stays dry.
// Three squares around the camera, each four times as wide as the one before.

const ROOF_LEVELS = 3u;
const ROOF_SIDE = 256;
// How wide a cell of the first is, in meters.
const ROOF_CELL = 0.25;

struct Roofs {
    // xy: the cell in the middle
    middle: array<vec4i, ROOF_LEVELS>,
    // Which rows are looked at again: every `stride`, from `first` on.
    stride: u32,
    first: u32,
    // From how high up
    top: f32,
    unused: u32,
}

@group(0) @binding(41) var<uniform> roofs: Roofs;

fn roof_cell(level: u32) -> f32 {
    return ROOF_CELL * f32(1u << (2u * level));
}

fn roof_slot(level: u32, cell: vec2i) -> u32 {
    let inside = vec2u(cell & vec2i(ROOF_SIDE - 1));
    return (level * u32(ROOF_SIDE) + inside.y) * u32(ROOF_SIDE) + inside.x;
}

// Says which cell is known there, and that something is.
fn roof_name(cell: vec2i) -> u32 {
    return 0x80000000u | (u32(cell.x) & 0x7fffu) | ((u32(cell.y) & 0x7fffu) << 15u);
}
