// What the shaders of fluids.rs share. For shaders that say `//#use fluid`.

// Must match `FluidData` in fluids.rs. Everything is in the space of its grid: cells, and seconds.
struct Fluid {
    // Where the first cell starts in the world, and how large each is in meters
    corner: vec3f,
    cell: f32,
    cells: vec3f,
    // The length of one step in seconds
    step: f32,
    // How many cells the grid went on since the last step
    shift: vec3f,
    is_fire: f32,
    // In meters a second, and how quickly it takes over
    wind: vec3f,
    drag: f32,
    // The box that gives it off
    source: vec3f,
    // How much is given off now. 1 is usual.
    strength: f32,
    source_half: vec3f,
    // How much heat lifts, in meters a second squared
    lift: f32,
    color: vec3f,
    // How much heat is gone each second
    cooling: f32,
    end_color: vec3f,
    has_end_color: f32,
    // How much smoke is gone each second
    fading: f32,
    // What pulls smoke down, in meters a second squared
    weight: f32,
    // How strongly air whirls by itself
    swirl: f32,
    // How much one meter of it hides
    thickness: f32,
    time: f32,
    seed: f32,
    // How high the whole is that it makes, in meters
    reach: f32,
    // If `solid` is known
    has_solid: f32,
    // How much room what comes out takes, in meters a second for each cell
    spread: f32,
    unused_1: f32,
    unused_2: f32,
    unused_3: f32,
}

@group(0) @binding(30) var<uniform> fluid: Fluid;

fn is_outside(cell: vec3i) -> bool {
    return any(cell < vec3i(0)) || any(cell >= vec3i(fluid.cells));
}
