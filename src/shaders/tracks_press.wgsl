// Presses marks into the map of soft ground, for tracks.rs.

// Must match `Mark` in tracks.rs.
struct Mark {
    place: vec2f,
    // The cosine and sine of where it points.
    way: vec2f,
    // Half of its length and width, in meters.
    half: vec2f,
    // From 0 to 1.
    depth: f32,
    // 0: round, 1: a shoe, 2: with corners.
    kind: u32,
}

@group(0) @binding(0) var<storage, read> marks: array<Mark>;
@group(0) @binding(1) var<storage, read_write> map: array<atomic<u32>>;

const SIDE = 2048;
const SQUARE = 0.02;
const CELLS = 4u;
const START = 4100u;
// How wide the wall of a mark and the edge around it are, in meters.
const WALL = 0.025;
const EDGE = 0.07;
const ACROSS = 64u;

// How far a place is from the outline of a mark, negative inside.
fn distance_to(mark: Mark, at: vec2f) -> f32 {
    switch mark.kind {
        case 1u: {
            // The ball of the foot and the heel, with a narrow part in between.
            let x = at.x / mark.half.x;
            let wide = mark.half.y * (0.78 + 0.22 * sin(x * 3.0 + 0.4));
            let end = mark.half.x - wide;
            return length(vec2f(at.x - clamp(at.x, -end, end), at.y)) - wide;
        }
        case 2u: {
            let over = abs(at) - mark.half;
            return length(max(over, vec2f(0.0))) + min(max(over.x, over.y), 0.0);
        }
        default: {
            let end = max(mark.half.x - mark.half.y, 0.0);
            return length(vec2f(at.x - clamp(at.x, -end, end), at.y)) - mark.half.y;
        }
    }
}

// Each group does one mark, in strips of 64 squares.
@compute @workgroup_size(64)
fn press(
    @builtin(workgroup_id) group: vec3u,
    @builtin(local_invocation_index) lane: u32,
) {
    let mark = marks[group.x];
    let reach = length(mark.half) + EDGE;
    let first = vec2i(floor((mark.place - reach) / SQUARE));
    let count = vec2u(ceil(vec2f(2.0 * reach / SQUARE))) + 1u;
    if lane == 0u {
        // With some space around it, for pixels that are next to it.
        let low = (first - 2) >> vec2u(5u);
        let high = (first + vec2i(count) + 2) >> vec2u(5u);
        for (var y = low.y; y <= high.y; y++) {
            for (var x = low.x; x <= high.x; x++) {
                atomicStore(&map[CELLS + u32((y & 63) * 64 + (x & 63))], 1u);
            }
        }
    }
    for (var i = lane; i < count.x * count.y; i += ACROSS) {
        let square = first + vec2i(vec2u(i % count.x, i / count.x));
        let away = (vec2f(square) + 0.5) * SQUARE - mark.place;
        let at = vec2f(dot(away, mark.way), dot(away, vec2f(-mark.way.y, mark.way.x)));
        let outside = distance_to(mark, at);
        let deep = mark.depth * (1.0 - smoothstep(-WALL * 0.5, WALL * 0.5, outside));
        let edge = mark.depth * smoothstep(-WALL * 0.5, WALL * 0.5, outside) * (1.0 - smoothstep(0.0, EDGE, outside));
        // What is deeper wins, and any depth wins over an edge. So the order makes no difference.
        let value = select(u32(edge * 65535.0), u32(deep * 65535.0) << 16u, deep > 0.02);
        let inside = square & vec2i(SIDE - 1);
        if value > 0u {
            atomicMax(&map[START + u32(inside.y * SIDE + inside.x)], value);
        }
    }
}
