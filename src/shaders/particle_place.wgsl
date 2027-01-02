//#use clouds
//#use sun_reaches
//#use fog_before
//#use particle_paths
//#use particle_look
// Works out where all particles are now and how much light gets to them, and keeps those that can be seen.

@group(0) @binding(4) var<storage, read> paths: array<Path>;
@group(0) @binding(5) var<storage, read_write> items: array<Item>;
@group(0) @binding(6) var<storage, read_write> drawn: Drawn;
@group(0) @binding(7) var<storage, read> lights: array<Light>;
@group(0) @binding(8) var<storage, read> materials: array<Material>;
@group(0) @binding(9) var<storage, read_write> corners: array<f32>;
@group(0) @binding(12) var shadow_map: texture_depth_2d_array;
@group(0) @binding(13) var shadow_sampler: sampler_comparison;
@group(0) @binding(14) var<uniform> views: array<View, VIEWS>;
// How air.wgsl added up the fog
@group(0) @binding(15) var fog_cells: texture_3d<f32>;
@group(0) @binding(16) var linear_sampler: sampler;
// How many lamps are near enough, and their numbers
@group(0) @binding(17) var<storage, read> lamps: array<u32>;

// Must match particle_sort.wgsl. The first four are what an indirect draw reads.
struct Drawn {
    vertices: u32,
    count: atomic<u32>,
    first_vertex: u32,
    first_instance: u32,
    // The bits of the smallest and the largest `Item::depth`
    nearest: atomic<u32>,
    farthest: atomic<u32>,
    // How many there are, seen or not
    total: u32,
}

// How much light goes on in a direction, for light that arrives with this cosine. 1 is as much as all
// around.
fn onward(cosine: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / pow(1.0 + g2 - 2.0 * g * cosine, 1.5);
}

fn last_event(slot: u32, number: u32, age: f32, version: u32, birth: Birth) -> Event {
    var event = start_of(birth);
    if slot == NO_PATH || paths[slot].number != number || paths[slot].version != version {
        return event;
    }
    for (var i = 0u; i < min(paths[slot].count, MOST_EVENTS); i++) {
        if paths[slot].events[i].age > age {
            break;
        }
        event = paths[slot].events[i];
    }
    return event;
}

// What fills its box. An `alpha` of 0 is for those that can't be seen.
fn drop_item(emitter: Emitter, number: u32, slot: u32) -> Item {
    var item: Item;
    let drop = drop_of(emitter, number);
    item.position = drop_place(emitter, drop);
    item.seed = drop.second.z;
    item.kind = emitter.kind;
    let sides = emitter.box;
    let to_edge = min(0.5 - drop.part, 0.5 + drop.part) * sides;
    let soft = select(0.15, 0.1 * min(sides.x, sides.z), emitter.has_center > 0.0);
    let edge = saturate(min(to_edge.x, to_edge.z) / soft)
        * select(saturate(to_edge.y / 0.15), 1.0, emitter.kind != DUST);
    let velocity = drop_velocity(emitter, drop);
    let speed = max(length(velocity), 1e-3);
    let now = frame.jitter.z;
    var radius: f32;
    if emitter.kind == RAIN {
        radius = 0.0016 + 0.001 * drop.second.y;
        item.alpha = 0.55 * edge;
        item.tail = item.position - velocity * 0.03;
    } else {
        let small = drop.second.y * drop.second.y;
        radius = select(0.002 + 0.004 * small, 0.006 + 0.012 * small, emitter.kind == SNOW);
        item.alpha = 0.9 * edge;
        // Dust drifts, and snow whirls, a little to all sides.
        let phases = drop.second * 2.0 * PI + now * vec3f(0.31, 0.23, 0.27) * (0.5 + drop.second);
        let wander = sin(phases * select(1.0, 3.0, emitter.kind == SNOW));
        item.position += wander * max(0.12 * f32(emitter.kind == DUST), emitter.swirl);
        item.tail = item.position;
    }
    if slot != NO_PATH && paths[slot].number == number
        && paths[slot].version == drop_version(emitter, drop) && paths[slot].count > 0u {
        let hit = paths[slot].events[0];
        let past = dot(item.position - hit.position, velocity) / (speed * speed);
        if past > 0.0 {
            item.alpha = 0.0;
            if emitter.kind == RAIN && emitter.on_hit != PASS && past < SPLASH_TIME {
                let part = past / SPLASH_TIME;
                item.kind = SPLASH;
                radius = 0.008 + 0.03 * sqrt(part);
                item.position = hit.position + vec3f(0.0, radius * 0.3, 0.0);
                item.tail = item.position;
                item.alpha = 0.35 * edge * (1.0 - part);
            } else if emitter.kind != RAIN && emitter.on_hit != PASS && past < MELTS_AFTER {
                item.position = hit.position;
                item.tail = item.position;
                item.alpha = 0.9 * edge * (1.0 - past / MELTS_AFTER);
            }
        }
    }
    item.radius = radius * emitter.size;
    // None right in front of the camera's eye, where it would be a large blurred ball.
    let near = select(vec2f(0.25, 0.7), vec2f(0.6, 3.0), emitter.kind == RAIN);
    item.alpha *= smoothstep(near.x, near.y, distance(item.position, frame.camera_position.xyz));
    return item;
}

fn flying_item(emitter: Emitter, wave: Wave, number: u32, slot: u32, now: f32, piece: u32) -> Item {
    var item: Item;
    let birth = birth_of(emitter, wave, number, now);
    item.kind = emitter.kind;
    item.seed = birth.second.z;
    item.part = now / birth.life;
    if item.part >= 1.0 || now < 0.0 {
        return item;
    }
    // The line behind it is where it was before.
    let line = select(0.0, max(emitter.trail, 1.0 / 60.0), emitter.kind == SPARKS || emitter.trail > 0.0);
    let length = line / f32(emitter.pieces);
    let age = now - f32(piece) * length;
    if age < 0.0 {
        return item;
    }
    let event = last_event(slot, number, age, emitter.version, birth);
    if event.what == GONE {
        return item;
    }
    item.age = age;
    item.position = place_after(emitter, birth, event, age);
    let before = max(age - length, 0.0);
    // At a bounce, the line has its corner there.
    item.tail = item.position;
    if line > 0.0 {
        item.tail = place_after(emitter, birth, event, max(before, event.age));
    }
    let larger = mix(1.0, emitter.end_size, item.part);
    let fainter = mix(1.0, emitter.end_opacity, item.part);
    let thin = 1.0 - (f32(piece) + 0.5) / f32(emitter.pieces) * f32(emitter.trail > 0.0);
    if emitter.kind == SPARKS {
        item.radius = 0.004 * emitter.size * thin * larger;
        item.alpha = thin * fainter;
        // A line of several pieces has no ends between them.
        item.seed = f32(emitter.trail > 0.0);
        return item;
    }
    let part = item.part;
    // As far as it has come, as a part of its way
    let height = emitter.reach * (1.0 - pow(1.0 - part, 1.6)) * (0.75 + 0.5 * birth.second.x);
    let uneven = 0.8 + 0.4 * birth.second.z;
    if emitter.kind == FIRE {
        item.radius = (0.5 * birth.width + 0.05 + 0.1 * emitter.reach) * (1.0 - 0.5 * part) * uneven;
        item.alpha = smoothstep(0.0, 0.1, part) * (1.0 - part * part);
    } else {
        item.radius = (0.45 * birth.width + 0.05 + 0.2 * height) * uneven;
        item.alpha = 0.55 * smoothstep(0.0, 0.12, part) * pow(1.0 - part, 1.5);
    }
    item.radius *= emitter.size * thin * larger;
    item.alpha *= thin * fainter;
    return item;
}

fn item_of(index: u32) -> Item {
    let wave = waves[wave_of(index, true)];
    let emitter = emitters[wave.emitter];
    let place = index - wave.pieces_before;
    let particle = place / emitter.pieces;
    var item: Item;
    if particle >= wave.count {
        return item;
    }
    let number = wave.first + particle * wave.stride;
    let slot = path_of(wave, particle);
    if emitter.kind == DUST || emitter.kind == RAIN || emitter.kind == SNOW {
        item = drop_item(emitter, number, slot);
    } else {
        item = flying_item(emitter, wave, number, slot, wave.age - f32(particle) * wave.step,
            place % emitter.pieces);
    }
    item.kind |= wave.emitter << 8u;
    item.id = index;
    return item;
}

fn light_up(item: ptr<function, Item>, direction: vec3f, distance: f32) {
    let position = (*item).position;
    let kind = (*item).kind & 0xffu;
    if kind == SPARKS || kind == FIRE {
        return;
    }
    var around = vec3f(0.0);
    if uses(USE_SKY) {
        around = (sky_irradiance(vec3f(0.0, 1.0, 0.0)) + sky_irradiance(vec3f(0.0, -1.0, 0.0))) * 0.5;
    }
    if uses(USE_LIGHTS) {
        for (var i = 1u; i <= lamps[0]; i++) {
            let light = lights[lamps[i]];
            let way = light.position - position;
            // Inside of smoke, a lamp isn't endlessly bright.
            let away = max(length(way), (*item).radius * 0.5 + 0.05);
            if away < light.range {
                let cosine = dot(direction, way) / max(length(way), 1e-4);
                around += light.color * falloff(away, light.range) * 0.5 * onward(cosine, 0.35);
            }
        }
    }
    (*item).around = around;
    if uses(USE_SUN) {
        let cosine = dot(direction, frame.sun_direction.xyz);
        let g = select(0.6, 0.35, kind == SMOKE);
        (*item).sun = frame.sun_color.rgb * sun_reaches(position, 0.0005)
            * cloud_shadow(position) * onward(cosine, g) * 0.5;
    }
}

@compute @workgroup_size(64)
fn place(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= drawn.total {
        return;
    }
    var item = item_of(id.x);
    if item.alpha <= 0.001 {
        return;
    }
    let from_camera = item.position - frame.camera_position.xyz;
    let distance = max(length(from_camera), 1e-3);
    let direction = from_camera / distance;
    let reach = item.radius + length(item.tail - item.position);
    for (var i = 0u; i < 5u; i++) {
        let plane = views[0].planes[i];
        if dot(plane.xyz, item.position) + plane.w < -reach {
            return;
        }
    }
    let clip = frame.view_projection * vec4f(item.position, 1.0);
    item.depth = max(clip.w, 1e-3);
    let uv = clip.xy / item.depth * vec2f(0.5, -0.5) + 0.5;
    item.fog = fog_before(saturate(uv), direction, distance);
    light_up(&item, direction, distance);
    let slot = atomicAdd(&drawn.count, 1u);
    items[slot] = item;
    atomicMin(&drawn.nearest, bitcast<u32>(item.depth));
    atomicMax(&drawn.farthest, bitcast<u32>(item.depth));
}

// For the path tracer: all of them, each in its own place, and with the corners of something that rays can
// hit around it.
@compute @workgroup_size(64)
fn place_all(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= drawn.total {
        return;
    }
    var item = item_of(id.x);
    item.around = particle_color(item, materials[emitters[item.kind >> 8u].material].color);
    items[id.x] = item;
    // Two pyramids with a square between them, which a ball fits in, or longer ones around a line.
    var end = item.position;
    if is_line(item.kind & 0xffu) {
        end = item.tail;
    }
    let way = item.position - end;
    let length = length(way);
    let up = select(vec3f(0.0, 1.0, 0.0), way / max(length, 1e-9), length > 1e-6);
    let side = normalize(cross(up, select(vec3f(0.0, 0.0, 1.0), vec3f(1.0, 0.0, 0.0), abs(up.x) < 0.7)));
    let other = cross(up, side);
    let is_there = f32(item.alpha > 0.001);
    // At least a pixel from the camera: see particle_veil.wgsl.
    let pixel = 1.4 * frame.slopes.y * frame.size.w * distance(item.position, frame.camera_position.xyz);
    let wide = max(item.radius, pixel) * select(1.75, 2.5, length > 0.0) * is_there;
    let high = wide + 1.1 * length * is_there;
    let middle = (item.position + end) * 0.5;
    var around = array(middle + up * high, middle - up * high, middle + side * wide,
        middle + other * wide, middle - side * wide, middle - other * wide);
    for (var i = 0u; i < 6u; i++) {
        corners[id.x * 18u + i * 3u] = around[i].x;
        corners[id.x * 18u + i * 3u + 1u] = around[i].y;
        corners[id.x * 18u + i * 3u + 2u] = around[i].z;
    }
}
