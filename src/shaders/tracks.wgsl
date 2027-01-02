// What feet and things leave in soft ground, for tracks.rs.

// Where the middle of the map is (x and z as numbers of its squares), 64 x 64 cells of 32 squares that say if
// anything is in them, and then the map: for each square how
// deep it is pressed in, in the upper half, and how far the edge around that rises, in the lower half.
@group(0) @binding(40) var<storage, read> tracks: array<u32>;

// Must match tracks.rs.
const TRACKS_SIDE = 2048;
const TRACKS_SQUARE = 0.02;
const TRACKS_CELLS = 4u;
const TRACKS_START = 4100u;
// How high the edge gets, as a part of how deep the ground can be pressed in.
const TRACKS_EDGE = 0.3;

// How high a square is, if the deepest place is at -1.
fn track_square(at: vec2i) -> f32 {
    let inside = at & vec2i(TRACKS_SIDE - 1);
    let value = tracks[TRACKS_START + u32(inside.y * TRACKS_SIDE + inside.x)];
    return select(f32(value & 0xffffu) * TRACKS_EDGE, -f32(value >> 16u), value > 0xffffu) / 65535.0;
}

fn track_height(place: vec2f) -> f32 {
    let at = place / TRACKS_SQUARE - 0.5;
    let low = vec2i(floor(at));
    let part = at - floor(at);
    return mix(
        mix(track_square(low), track_square(low + vec2i(1, 0)), part.x),
        mix(track_square(low + vec2i(0, 1)), track_square(low + vec2i(1, 1)), part.x), part.y);
}

struct Pressed {
    // How far from the surface to what is seen, in meters.
    moved: vec3f,
    normal: vec3f,
    // From 0 to 1.
    depth: f32,
}

// What is seen of soft ground that can be pressed in by `soft` meters. `view` goes towards the camera.
fn pressed_ground(position: vec3f, normal: vec3f, view: vec3f, soft: f32) -> Pressed {
    var out = Pressed(vec3f(0.0), normal, 0.0);
    // Nothing is known further away than about 20 meters, and it gets less towards there.
    let middle = vec2f(f32(bitcast<i32>(tracks[0])), f32(bitcast<i32>(tracks[1]))) * TRACKS_SQUARE;
    let far = distance(position.xz, middle);
    let share = (1.0 - smoothstep(13.0, 19.0, far)) * smoothstep(0.3, 0.7, normal.y);
    if share <= 0.0 {
        return out;
    }
    // Most of the ground is as it was. What is in a cell includes all that is looked at from a place in it.
    let cell = (vec2i(floor(position.xz / TRACKS_SQUARE)) >> vec2u(5u)) & vec2i(63);
    if tracks[TRACKS_CELLS + u32(cell.y * 64 + cell.x)] == 0u {
        return out;
    }
    let deep = soft * share;
    // Along the surface for each meter into it. Not endless where it is seen from the side.
    let down = max(dot(view, normal), 0.15);
    let along = (normal * dot(view, normal) - view) / down;
    var depth = 0.0;
    var last = 0.0;
    var gap = -track_height(position.xz) * deep;
    if gap > 0.0 || dot(along.xz, along.xz) > 0.01 {
        // Down to the first step that is in the ground, then to between that and the one before.
        for (var i = 1; i <= 12; i++) {
            if gap <= depth {
                break;
            }
            last = depth;
            depth = deep * f32(i) / 12.0;
            gap = -track_height(position.xz + along.xz * depth) * deep;
        }
        for (var i = 0; i < 4; i++) {
            let middle = (last + depth) * 0.5;
            if -track_height(position.xz + along.xz * middle) * deep > middle {
                last = middle;
            } else {
                depth = middle;
            }
        }
    }
    out.moved = along * depth - normal * depth;
    let at = position.xz + along.xz * depth;
    let step = TRACKS_SQUARE;
    let slope = vec2f(
        track_height(at + vec2f(step, 0.0)) - track_height(at - vec2f(step, 0.0)),
        track_height(at + vec2f(0.0, step)) - track_height(at - vec2f(0.0, step))) * deep / (2.0 * step);
    out.normal = normalize(normal - vec3f(slope.x, 0.0, slope.y));
    out.depth = saturate(-track_height(at)) * share;
    return out;
}

// How far something that is moved on a surface gets on the images of its material.
fn moved_on_images(place: Place, moved: vec3f) -> vec2f {
    let xx = dot(place.x, place.x);
    let xy = dot(place.x, place.y);
    let yy = dot(place.y, place.y);
    let size = xx * yy - xy * xy;
    if size <= 1e-20 {
        return vec2f(0.0);
    }
    let x = dot(moved, place.x);
    let y = dot(moved, place.y);
    return (place.uv_x * (x * yy - y * xy) + place.uv_y * (y * xx - x * xy)) / size;
}

// Pressed ground is darker: it is wetter, and light gets lost between its walls.
fn pressed_color(color: vec3f, depth: f32) -> vec3f {
    return color * (1.0 - 0.4 * depth);
}
