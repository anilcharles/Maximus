//#use particle_paths
//#use particle_look
// Puts particles in order, the furthest first, in a time that only depends on how many there are: they are
// counted into slices of depth, which are then put in order one by one.

@group(0) @binding(4) var<storage, read> items: array<Item>;
@group(0) @binding(5) var<storage, read> drawn: Drawn;
// Where each slice starts in `order`. While counting, how many are in it.
@group(0) @binding(6) var<storage, read_write> slices: array<atomic<u32>, SLICES>;
@group(0) @binding(7) var<storage, read_write> order: array<u32>;

// Must match `Drawn` in particle_place.wgsl.
struct Drawn {
    vertices: u32,
    count: u32,
    first_vertex: u32,
    first_instance: u32,
    nearest: u32,
    farthest: u32,
    total: u32,
}

// Must match `SLICES` in particles.rs.
const SLICES = 65536u;
const BLOCK = 256u;
// A fuller slice stays as it is. That only happens if nearly all are at the same depth.
const MOST_IN_SLICE = 64u;

fn slice_of(depth: f32) -> u32 {
    let near = bitcast<f32>(drawn.nearest);
    let far = bitcast<f32>(drawn.farthest);
    // Thinner near the camera, where more are close to each other.
    let part = log(far / depth) / max(log(far / near), 1e-6);
    return min(u32(saturate(part) * f32(SLICES)), SLICES - 1u);
}

@compute @workgroup_size(64)
fn count(@builtin(global_invocation_id) id: vec3u) {
    if id.x < drawn.count {
        atomicAdd(&slices[slice_of(items[id.x].depth)], 1u);
    }
}

var<workgroup> sums: array<u32, BLOCK>;

@compute @workgroup_size(BLOCK)
fn add_up(@builtin(local_invocation_index) block: u32) {
    var sum = 0u;
    for (var i = 0u; i < BLOCK; i++) {
        sum += atomicLoad(&slices[block * BLOCK + i]);
    }
    sums[block] = sum;
    workgroupBarrier();
    var start = 0u;
    for (var i = 0u; i < block; i++) {
        start += sums[i];
    }
    for (var i = 0u; i < BLOCK; i++) {
        start += atomicExchange(&slices[block * BLOCK + i], start);
    }
}

// Afterwards, each slice starts where the one after it did.
@compute @workgroup_size(64)
fn hand_out(@builtin(global_invocation_id) id: vec3u) {
    if id.x < drawn.count {
        order[atomicAdd(&slices[slice_of(items[id.x].depth)], 1u)] = id.x;
    }
}

fn comes_first(a: u32, b: u32) -> bool {
    let depths = vec2f(items[a].depth, items[b].depth);
    return depths.x > depths.y || depths.x == depths.y && items[a].id < items[b].id;
}

@compute @workgroup_size(64)
fn tidy(@builtin(global_invocation_id) id: vec3u) {
    var start = 0u;
    if id.x > 0u {
        start = atomicLoad(&slices[id.x - 1u]);
    }
    let end = atomicLoad(&slices[id.x]);
    if end - start > MOST_IN_SLICE {
        return;
    }
    for (var i = start + 1u; i < end; i++) {
        let moved = order[i];
        var place = i;
        while place > start && comes_first(moved, order[place - 1u]) {
            order[place] = order[place - 1u];
            place--;
        }
        order[place] = moved;
    }
}
