// Finds the memory of a place in the scene. Places are larger further away, so that they look about
// as large. From "World-Space Spatiotemporal Path Resampling for Path Tracing" (Boissé, 2021), and
// others who keep light in a hash table.

@group(0) @binding(28) var<storage, read_write> memory: array<atomic<u32>>;

const NO_CELL = 0xffffffffu;

fn cell_size(position: vec3f) -> f32 {
    let distance = length(position - frame.camera_position.xyz);
    return exp2(floor(log2(max(distance, 0.5) * CELL_SCALE)));
}

// The first word of the cell for a surface, after its name. With `add`, there will be one unless
// the table is full there.
fn find_cell(position: vec3f, normal: vec3f, add: bool) -> u32 {
    let size = cell_size(position);
    let place = vec3u(vec3i(floor(position / size)));
    let n = abs(normal);
    let axis = select(select(2u, 1u, n.y >= n.z), 0u, n.x >= max(n.y, n.z));
    let side = axis * 2u + u32(normal[axis] < 0.0);
    let kind = u32(i32(log2(size)) + 64) * 8u + side;
    let hash = pcg(place.x + pcg(place.y + pcg(place.z + pcg(kind))));
    // Another number for the same place, never 0, to tell apart those that start in the same slot.
    let name = (pcg(place.z ^ pcg(place.x ^ pcg(place.y ^ pcg(kind + 77u)))) | 1u);
    for (var i = 0u; i < 8u; i++) {
        let start = (hash + i) % CELLS * CELL_WORDS;
        var known = atomicLoad(&memory[start]);
        if known == 0u {
            if !add {
                return NO_CELL;
            }
            let result = atomicCompareExchangeWeak(&memory[start], 0u, name);
            known = select(result.old_value, name, result.exchanged);
        }
        if known == name {
            return start + 1u;
        }
    }
    return NO_CELL;
}
