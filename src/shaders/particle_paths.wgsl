// Where particles are at a time. It follows from formulas alone, so nothing is moved on from one picture
// to the next. Only where they hit something has to be known, and particle_solve.wgsl finds that once. For
// shaders that say `//#use particle_paths`.

@group(0) @binding(1) var<storage, read> emitters: array<Emitter>;
@group(0) @binding(2) var<storage, read> waves: array<Wave>;
// Where the boxes of emitters were, as the rows of matrices.
@group(0) @binding(3) var<storage, read> places: array<mat3x4f>;
@group(0) @binding(10) var particle_noise: texture_3d<f32>;
@group(0) @binding(11) var particle_sampler: sampler;

// Must match `OnHit` in particle_settings.rs.
const PASS = 0u;
const BOUNCE = 1u;
const STAY = 2u;

const NO_PATH = 0xffffffffu;
// How long a splash is seen, and how long snow stays, in seconds.
const SPLASH_TIME = 0.16;
const MELTS_AFTER = 4.0;

// Must match `EmitterData` in particles.rs.
struct Emitter {
    kind: u32,
    material: u32,
    seed: u32,
    on_hit: u32,
    // 0 if nothing is in the way of its particles.
    hits: u32,
    // Changes whenever all ways have to be found again.
    version: u32,
    // How many pieces the line of each particle has.
    pieces: u32,
    // How large they are in the end, and how much of them can be seen then, as a part of at first.
    end_size: f32,
    life: f32,
    reach: f32,
    size: f32,
    spread: f32,
    // Meters per second, per second, downwards.
    gravity: f32,
    drag: f32,
    swirl: f32,
    bounce: f32,
    wind: vec3f,
    trail: f32,
    end_color: vec3f,
    has_end_color: f32,
    // Where the box was `age` seconds ago is at `first_place + place_now + age / place_step`.
    first_place: u32,
    place_count: u32,
    place_now: f32,
    place_step: f32,
    // For what fills its box: how large that is, how far the slowest have moved by now, as a part of it,
    // and how many whole boxes more.
    box: vec3f,
    // 1 if things in the scene move.
    world_moves: f32,
    moved: vec3f,
    // 1 if the box is around the camera, and what is in it stays where it is in the world.
    has_center: f32,
    moved_boxes: vec3i,
    end_opacity: f32,
    // How fast those of middle speed fall, in the space of the box.
    falling: vec3f,
    padding_3: u32,
}

// Particles that come one after the other at the same pace, or all at once. Must match `Wave` in
// particles.rs.
struct Wave {
    emitter: u32,
    // The number of its first particle, which everything random about it comes from.
    first: u32,
    count: u32,
    // How many particles, and how many pieces of them, are in the waves before.
    before: u32,
    pieces_before: u32,
    // How old the first is, and how much younger each one after it.
    age: f32,
    step: f32,
    // Where it starts in `paths`, or NO_PATH. Then how many places there are, which particles take by their
    // numbers, or 0 if each has one of its own.
    first_path: u32,
    path_count: u32,
    // The place of its first particle among those.
    path_start: u32,
    // How much larger the number of each is than of the one before.
    stride: u32,
    // Where the box is for these in `places`, or NO_PATH if it is where the emitter's is.
    place: u32,
}

// From here on, a particle flies freely.
struct Event {
    position: vec3f,
    age: f32,
    velocity: vec3f,
    // FLIES, RESTS or GONE
    what: f32,
}
const FLIES = 0.0;
const RESTS = 1.0;
const GONE = 2.0;

const MOST_EVENTS = 6u;

struct Path {
    number: u32,
    version: u32,
    count: u32,
    // How old the particle was when this was found out.
    checked: f32,
    events: array<Event, MOST_EVENTS>,
}

fn particle_color(item: Item, color: vec3f) -> vec3f {
    let emitter = emitters[item.kind >> 8u];
    return mix(color, emitter.end_color, emitter.has_end_color * smoothstep(0.1, 0.9, item.part));
}

// pcg3d, from "Hash Functions for GPU Rendering" (Jarzynski and Olano, 2020).
fn mixed(given: vec3u) -> vec3u {
    var v = given * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v ^= v >> vec3u(16u);
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return v;
}

// From 0 to 1, without 1.
fn chances(number: u32, seed: u32, which: u32) -> vec3f {
    return vec3f(mixed(vec3u(number, seed, which)) >> vec3u(8u)) / 16777216.0;
}

// The wave that a particle is in. With `pieces`, `index` counts those.
fn wave_of(index: u32, pieces: bool) -> u32 {
    var low = 0u;
    var high = arrayLength(&waves);
    while high - low > 1u {
        let middle = (low + high) / 2u;
        let before = select(waves[middle].before, waves[middle].pieces_before, pieces);
        if before <= index {
            low = middle;
        } else {
            high = middle;
        }
    }
    return low;
}

fn box_at(emitter: Emitter, age: f32) -> mat3x4f {
    let place = clamp(emitter.place_now + age / emitter.place_step, 0.0, f32(emitter.place_count - 1u));
    let first = emitter.first_place + u32(place);
    let next = min(first + 1u, emitter.first_place + emitter.place_count - 1u);
    let part = fract(place);
    return places[first] * (1.0 - part) + places[next] * part;
}

fn box_point(rows: mat3x4f, point: vec3f) -> vec3f {
    return vec4f(point, 1.0) * rows;
}

fn box_turned(rows: mat3x4f, way: vec3f) -> vec3f {
    return vec4f(way, 0.0) * rows;
}

// The sides of a box, in meters.
fn box_sides(rows: mat3x4f) -> vec3f {
    let sides = transpose(rows);
    return max(vec3f(length(sides[0]), length(sides[1]), length(sides[2])), vec3f(1e-4));
}

// The speed that gravity, air and wind lead to in the end.
fn last_velocity(emitter: Emitter) -> vec3f {
    return emitter.wind - vec3f(0.0, emitter.gravity / emitter.drag, 0.0);
}

// Gravity, and air that slows things down the more, the faster they are. This is exact for any time.
fn flown(emitter: Emitter, velocity: vec3f, time: f32) -> vec3f {
    let last = last_velocity(emitter);
    return last * time + (velocity - last) * (1.0 - exp(-emitter.drag * time)) / emitter.drag;
}

fn velocity_after(emitter: Emitter, velocity: vec3f, time: f32) -> vec3f {
    let last = last_velocity(emitter);
    return last + (velocity - last) * exp(-emitter.drag * time);
}

struct Birth {
    position: vec3f,
    velocity: vec3f,
    // From here on, it isn't there any more.
    life: f32,
    // As wide as what it comes from
    width: f32,
    // Random numbers
    first: vec3f,
    second: vec3f,
}

fn birth_of(emitter: Emitter, wave: Wave, number: u32, age: f32) -> Birth {
    var birth: Birth;
    birth.first = chances(number, emitter.seed, 0u);
    birth.second = chances(number, emitter.seed, 1u);
    var box: mat3x4f;
    if wave.place == NO_PATH {
        box = box_at(emitter, age);
    } else {
        box = places[wave.place];
    }
    let sides = box_sides(box);
    birth.position = box_point(box, birth.first - 0.5);
    birth.width = min(sides.x, sides.z);
    birth.life = emitter.life;
    let turn = birth.second.y * 2.0 * PI;
    let around = vec3f(cos(turn), 0.0, sin(turn));
    var way: vec3f;
    if emitter.kind == SPARKS {
        // Some go out early.
        birth.life *= 0.4 + 0.6 * birth.first.z;
        let up = sqrt(2.0 * 9.81 * emitter.reach) * (0.35 + 0.65 * birth.second.x);
        way = vec3f(0.0, up, 0.0) + around * up * 1.5 * emitter.spread * sqrt(birth.second.z);
    } else {
        // So fast that it gets as far as it should in its life, and is slow in the end.
        let height = emitter.reach * (0.75 + 0.5 * birth.second.x);
        let slow = 0.25 * height / emitter.life;
        let up = slow + 0.75 * height * emitter.drag / (1.0 - exp(-emitter.drag * emitter.life));
        let middle = vec3f(birth.first.x - 0.5, 0.0, birth.first.z - 0.5);
        way = vec3f(0.0, up, 0.0) + (around * birth.second.z + middle) * up * emitter.spread;
        if emitter.kind == FIRE {
            // Hot air is drawn to the middle.
            way -= middle * sides * 0.9 * emitter.drag / (1.0 - exp(-emitter.drag * emitter.life));
        }
    }
    // Near 1, to all sides alike.
    let upright = 2.0 * birth.first.y - 1.0;
    let all_sides = vec3f(around.x, 0.0, around.z) * sqrt(1.0 - upright * upright)
        + vec3f(0.0, upright, 0.0);
    let to_all = smoothstep(0.5, 1.0, emitter.spread);
    way = mix(way, all_sides * length(way) * (0.3 + 0.7 * sqrt(birth.second.z)), to_all);
    birth.velocity = box_turned(box, way.x * vec3f(1.0, 0.0, 0.0) / sides.x
        + way.y * vec3f(0.0, 1.0, 0.0) / sides.y + way.z * vec3f(0.0, 0.0, 1.0) / sides.z);
    return birth;
}

// How far whirls have moved a particle. Those that started near each other go along together.
fn whirled(emitter: Emitter, birth: Birth, age: f32) -> vec3f {
    if emitter.swirl == 0.0 {
        return vec3f(0.0);
    }
    let place = birth.position * 0.9 + (birth.second - 0.5) * 0.9 + vec3f(0.0, -age * 0.8, age * 0.25);
    let way = textureSampleLevel(particle_noise, particle_sampler, place / 4.0, 0.0).gba * 2.0 - 1.0;
    let turn = birth.second.y * 2.0 * PI;
    let own = vec3f(sin(turn + age * 2.1), 0.0, cos(turn * 1.7 + age * 1.7)) * 0.3;
    return (way * 2.0 + own) * emitter.swirl * (1.0 - exp(-age * 1.2));
}

fn start_of(birth: Birth) -> Event {
    return Event(birth.position, 0.0, birth.velocity, FLIES);
}

fn place_after(emitter: Emitter, birth: Birth, event: Event, age: f32) -> vec3f {
    if event.what == RESTS {
        return event.position;
    }
    return event.position + flown(emitter, event.velocity, age - event.age)
        + whirled(emitter, birth, age) - whirled(emitter, birth, event.age);
}

// What fills its box: who leaves it on one side comes back on the other, somewhere else there.
struct Drop {
    // As a part of the box, from its middle
    part: vec3f,
    // Different each time it comes back.
    turn: vec3i,
    // How many times as fast as the slowest it is.
    pace: f32,
    first: vec3f,
    second: vec3f,
}

fn drop_of(emitter: Emitter, number: u32) -> Drop {
    var drop: Drop;
    drop.first = chances(number, emitter.seed, 0u);
    drop.second = chances(number, emitter.seed, 1u);
    // Whole numbers, so that `moved` can start again at 0 after each box.
    let pace = 10 + i32(drop.second.x * 13.0);
    drop.pace = f32(pace);
    let middle = places[emitter.first_place];
    // Around the camera, the box moves, but not what is in it.
    let center = vec3f(middle[0].w, middle[1].w, middle[2].w) / emitter.box
        * emitter.has_center;
    let moved = emitter.moved * drop.pace;
    let high = drop.first.y + moved.y - center.y;
    drop.turn.y = -i32(floor(high + 0.5)) - pace * emitter.moved_boxes.y;
    var sides = drop.first.xz;
    if emitter.kind != DUST {
        sides = chances(number, emitter.seed + 7u, bitcast<u32>(drop.turn.y)).xz;
    }
    let wide = sides + moved.xz - center.xz;
    let across = -vec2i(floor(wide + 0.5)) - pace * emitter.moved_boxes.xz;
    drop.turn = vec3i(across.x, drop.turn.y, across.y);
    drop.part = fract(vec3f(wide.x, high, wide.y) + 0.5) - 0.5;
    return drop;
}

fn drop_place(emitter: Emitter, drop: Drop) -> vec3f {
    return box_point(places[emitter.first_place], drop.part);
}

fn drop_velocity(emitter: Emitter, drop: Drop) -> vec3f {
    let box = places[emitter.first_place];
    return box_turned(box, emitter.falling * drop.pace / 16.0 / emitter.box);
}

fn drop_version(emitter: Emitter, drop: Drop) -> u32 {
    return mixed(bitcast<vec3u>(drop.turn)).x ^ (emitter.version * 0x9e3779b9u);
}

// The place of a particle in `paths`. `index` is its place in the wave.
fn path_of(wave: Wave, index: u32) -> u32 {
    if wave.first_path == NO_PATH || wave.path_count == 0u {
        return select(wave.first_path + index, NO_PATH, wave.first_path == NO_PATH);
    }
    return wave.first_path + (wave.path_start + index) % wave.path_count;
}
