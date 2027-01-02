//#use particle_paths
//#use particle_look
// Finds where particles hit the scene. Usually this happens only once for each, when it is new: its whole way
// is followed with rays. See particles.rs.

@group(0) @binding(4) var<storage, read_write> paths: array<Path>;
@group(0) @binding(5) var world: acceleration_structure;
@group(0) @binding(6) var<storage, read> objects: array<Object>;
@group(0) @binding(7) var<storage, read> meshes: array<vec4u>;
@group(0) @binding(8) var<storage, read> vertices: array<f32>;
@group(0) @binding(9) var<storage, read> indices: array<u32>;

// What doesn't glow, and what is see-through. Must match the masks in rays.rs.
const SOLID = 5u;
// The most rays for one particle.
const MOST_RAYS = 28u;
// For how long a way is taken to be straight, in seconds.
const STRAIGHT = 0.1;
// Ways are looked at again after this many seconds if things move.
const AGAIN = 0.25;
// Slower than this, it stays where it is, in meters per second.
const SLOW = 0.35;
// How far above a roof rain is looked for.
const ABOVE = 100.0;

struct Found {
    hits: bool,
    part: f32,
    normal: vec3f,
}

fn corner(mesh: vec4u, index: u32) -> vec3f {
    let i = (indices[mesh.x + index] + mesh.y) * 6u;
    return vec3f(vertices[i], vertices[i + 1u], vertices[i + 2u]);
}

// Leaves and whatever else has holes is no obstacle.
fn between(start: vec3f, end: vec3f) -> Found {
    var found = Found(false, 1.0, vec3f(0.0, 1.0, 0.0));
    let way = end - start;
    if dot(way, way) < 1e-12 {
        return found;
    }
    var query: ray_query;
    rayQueryInitialize(&query, world, RayDesc(RAY_FLAG_CULL_NO_OPAQUE, SOLID, 0.0, 1.0, start, way));
    while rayQueryProceed(&query) {}
    let hit = rayQueryGetCommittedIntersection(&query);
    if hit.kind == RAY_QUERY_INTERSECTION_NONE {
        return found;
    }
    let object = objects[hit.instance_custom_data];
    let mesh = meshes[object.mesh];
    let first = hit.primitive_index * 3u;
    let a = transform_point(object.model, corner(mesh, first));
    let b = transform_point(object.model, corner(mesh, first + 1u));
    let c = transform_point(object.model, corner(mesh, first + 2u));
    let normal = cross(b - a, c - a);
    found.hits = true;
    found.part = hit.t;
    if dot(normal, normal) > 0.0 {
        found.normal = normalize(normal) * select(1.0, -1.0, dot(normal, way) > 0.0);
    }
    return found;
}

// For rain and snow, one ray along the whole way down, from high above.
fn solve_drop(emitter: Emitter, slot: u32, number: u32) {
    let drop = drop_of(emitter, number);
    let version = drop_version(emitter, drop);
    let is_known = paths[slot].number == number && paths[slot].version == version;
    let now = frame.jitter.z;
    let is_old = emitter.world_moves > 0.0
        && abs(now - paths[slot].checked) > AGAIN * (0.75 + 0.5 * drop.second.z);
    if is_known && !is_old {
        return;
    }
    paths[slot].number = number;
    paths[slot].version = version;
    paths[slot].checked = now;
    paths[slot].count = 0u;
    let velocity = drop_velocity(emitter, drop);
    let speed = length(velocity);
    if speed < 1e-3 {
        return;
    }
    let way = velocity / speed;
    let place = drop_place(emitter, drop);
    let high = length(box_sides(places[emitter.first_place])) + ABOVE;
    let start = place - way * high;
    let end = place + way * (high - ABOVE);
    let found = between(start, end);
    if found.hits {
        paths[slot].count = 1u;
        paths[slot].events[0] = Event(mix(start, end, found.part) + found.normal * 0.004, 0.0,
            found.normal, RESTS);
    }
}

@compute @workgroup_size(64)
fn solve(@builtin(global_invocation_id) id: vec3u) {
    let wave = waves[wave_of(id.x, false)];
    let index = id.x - wave.before;
    if index >= wave.count {
        return;
    }
    let emitter = emitters[wave.emitter];
    if emitter.hits == 0u {
        return;
    }
    let number = wave.first + index * wave.stride;
    let slot = path_of(wave, index);
    if emitter.kind == RAIN || emitter.kind == SNOW {
        solve_drop(emitter, slot, number);
        return;
    }
    let now = wave.age - f32(index) * wave.step;
    let is_known = paths[slot].number == number && paths[slot].version == emitter.version
        && now >= paths[slot].checked - 1e-3;
    if is_known && (emitter.world_moves == 0.0 || now - paths[slot].checked < AGAIN) {
        return;
    }
    let birth = birth_of(emitter, wave, number, now);
    var event = start_of(birth);
    var count = 0u;
    var from_age = 0.0;
    if is_known {
        // What was, stays. Only what comes is looked at again.
        count = paths[slot].count;
        while count > 0u && paths[slot].events[count - 1u].age > now {
            count--;
        }
        if count > 0u {
            event = paths[slot].events[count - 1u];
        }
        from_age = now;
        if event.what == RESTS && emitter.on_hit == BOUNCE && birth.life > now {
            // It falls if what it lay on is gone.
            let below = between(event.position, event.position - vec3f(0.0, 0.05, 0.0));
            if !below.hits && count < MOST_EVENTS {
                event = Event(event.position, now, vec3f(0.0), FLIES);
                paths[slot].events[count] = event;
                count++;
            }
        }
    }
    var age = max(from_age, event.age);
    var place = place_after(emitter, birth, event, age);
    let step = max(STRAIGHT, (birth.life - age) / f32(MOST_RAYS - 8u));
    for (var i = 0u; i < MOST_RAYS; i++) {
        if event.what != FLIES || age >= birth.life || count >= MOST_EVENTS {
            break;
        }
        let next_age = min(age + step, birth.life);
        let next = place_after(emitter, birth, event, next_age);
        let found = between(place, next);
        if !found.hits {
            age = next_age;
            place = next;
            continue;
        }
        let hit_age = mix(age, next_age, found.part);
        let hit_place = mix(place, next, found.part) + found.normal * 0.004;
        let velocity = velocity_after(emitter, event.velocity, hit_age - event.age);
        event = Event(hit_place, hit_age, vec3f(0.0), GONE);
        if emitter.on_hit == STAY {
            event.what = RESTS;
        } else if emitter.on_hit == BOUNCE {
            let into = dot(velocity, found.normal);
            let along = velocity - found.normal * into;
            // Rubbing takes some of the speed along the surface, and not all bounce alike.
            let uneven = (chances(number, emitter.seed, 2u + count) - 0.5) * 0.3 * abs(into);
            event.velocity = along * (0.5 + 0.5 * emitter.bounce)
                + (found.normal * abs(into) + uneven) * emitter.bounce;
            event.what = FLIES;
            if abs(dot(event.velocity, found.normal)) < SLOW && found.normal.y > 0.5
                || count + 1u == MOST_EVENTS {
                event.what = RESTS;
            }
        }
        paths[slot].events[count] = event;
        count++;
        age = hit_age;
        place = hit_place;
    }
    paths[slot].number = number;
    paths[slot].version = emitter.version;
    paths[slot].count = count;
    paths[slot].checked = now;
}
