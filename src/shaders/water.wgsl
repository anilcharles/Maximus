//#use clouds
//#use sun_reaches
//#use picture_below
// Draws water on the lit picture, with waves, what is below it and what it mirrors.

@group(0) @binding(1) var<storage, read> waters: array<Object>;
@group(0) @binding(2) var<storage, read> materials: array<Material>;
// The picture and its depths without water, because what is drawn on can't be read.
@group(0) @binding(3) var below: texture_2d<f32>;
@group(0) @binding(4) var depth_below: texture_depth_2d;
@group(0) @binding(5) var linear_sampler: sampler;
@group(0) @binding(6) var<uniform> views: array<View, VIEWS>;
@group(0) @binding(7) var shadow_map: texture_depth_2d_array;
@group(0) @binding(8) var shadow_sampler: sampler_comparison;

// How waters move while a game plays, for currents.rs. Three numbers for each column, with two of 16 bits in
// each: how much higher than at the start it is now and was before, then how deep and how much foam, then how
// fast along itself and across. In thousandths.
struct Pool {
    corner: vec2f,
    along: vec2f,
    slope: vec2f,
    level: f32,
    square: f32,
    count: vec2u,
    first: u32,
    is_all: u32,
}
@group(0) @binding(9) var<storage, read> pools: array<Pool>;
@group(0) @binding(10) var<storage, read> columns: array<u32>;

// Must match `GRIDS` in water.rs.
const GRIDS = 65536u;
// Must match `SIDE` in water.rs.
const SIDE = 160u;
const WAVES = 9u;
const MIRROR_STEPS = 32u;

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) @interpolate(flat) water: u32,
    @location(1) position: vec3f,
    @location(2) now: vec3f,
    @location(3) before: vec3f,
    // How steep it is without the waves of the wind, and which way it goes.
    @location(4) steep: vec2f,
    @location(5) way: vec2f,
    // x: how deep, y: how much foam
    @location(6) deep: vec2f,
}

fn column(pool: Pool, at: vec2i) -> u32 {
    let inside = vec2u(clamp(at, vec2i(0), vec2i(pool.count) - 1));
    return (pool.first + inside.y * pool.count.x + inside.x) * 3u;
}

fn thousandths(pair: u32) -> vec2f {
    return vec2f(f32(i32(pair << 16u) >> 16u), f32(i32(pair) >> 16u)) / 1000.0;
}

fn higher(pool: Pool, at: vec2i) -> f32 {
    return thousandths(columns[column(pool, at)]).x;
}

// Shallow water has lower waves. Must match `Waters::find` in currents.rs.
fn calmed(deep: f32) -> f32 {
    return saturate(deep / 0.6);
}

// Small, uneven bumps: how steep they are.
fn bumps(place: vec2f) -> vec2f {
    let low = floor(place);
    let part = place - low;
    let smooth_part = part * part * part * (part * (part * 6.0 - 15.0) + 10.0);
    let slope = 30.0 * part * part * (part * (part - 2.0) + 1.0);
    let a = scattered(low);
    let b = scattered(low + vec2f(1.0, 0.0));
    let c = scattered(low + vec2f(0.0, 1.0));
    let d = scattered(low + 1.0);
    return slope * vec2f(mix(b - a, d - c, smooth_part.y), mix(c - a, d - b, smooth_part.x));
}

fn bump(place: vec2f) -> f32 {
    let low = floor(place);
    let part = smoothstep(vec2f(0.0), vec2f(1.0), place - low);
    return mix(mix(scattered(low), scattered(low + vec2f(1.0, 0.0)), part.x),
        mix(scattered(low + vec2f(0.0, 1.0)), scattered(low + 1.0), part.x), part.y);
}

fn scattered(place: vec2f) -> f32 {
    let wrapped = vec2u(vec2i(place));
    var mixed = wrapped.x * 1597334677u ^ wrapped.y * 3812015801u;
    mixed = (mixed ^ (mixed >> 15u)) * 2246822519u;
    return f32((mixed ^ (mixed >> 13u)) >> 8u) / 16777216.0;
}

struct Wave {
    // Which way it goes, times 2 pi / its length
    along: vec2f,
    height: f32,
    length: f32,
    speed: f32,
}

// Longer ones first. They go with the wind, more or less.
fn wave(number: u32, strength: f32) -> Wave {
    let i = f32(number);
    let wind = frame.wind.xy;
    let turn = atan2(wind.y, wind.x) + sin(i * 2.4 + 0.7) * 0.9;
    let length = 9.0 * pow(0.62, i);
    let per_meter = 2.0 * PI / length;
    // As in deep water.
    return Wave(vec2f(cos(turn), sin(turn)) * per_meter, length * 0.0065 * strength, length,
        sqrt(9.81 * per_meter));
}

// How high the waves are for the wind that blows.
fn wave_strength(water: Object) -> f32 {
    return water.sway * pow(length(frame.wind.xy) / 3.0, 0.8);
}

// xy: how steep the surface is along x and z, z: its height, w: how much of its steepness is lost
// with the waves that are too short for `smallest`.
fn waves(place: vec2f, time: f32, strength: f32, smallest: f32) -> vec4f {
    var found = vec4f(0.0);
    if strength <= 0.0 {
        return found;
    }
    for (var i = 0u; i < WAVES; i++) {
        let one = wave(i, strength);
        let seen = saturate(one.length / (2.0 * smallest) - 1.0);
        let phase = dot(one.along, place) - one.speed * time + f32(i) * 1.7;
        // Bent a little, or they would look like corrugated iron.
        let bent = phase + 0.6 * sin(dot(one.along.yx * vec2f(-0.37, 0.41), place) + f32(i));
        found += vec4f(one.along * cos(bent) * one.height, sin(bent) * one.height, 0.0) * seen;
        let steep = length(one.along) * one.height;
        found.w += steep * steep * 0.5 * (1.0 - seen * seen);
    }
    return found;
}

@vertex
fn vs_main(
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
) -> VertexOutput {
    if instance >= GRIDS {
        return moving(vertex, instance - GRIDS);
    }
    let water = waters[instance];
    let cell = vertex / 6u;
    let corner = array(vec2u(0u, 0u), vec2u(0u, 1u), vec2u(1u, 0u), vec2u(1u, 0u), vec2u(0u, 1u),
        vec2u(1u, 1u))[vertex % 6u];
    let at = vec2f(vec2u(cell % SIDE, cell / SIDE) + corner) / f32(SIDE) - 0.5;
    let flat = vec3f(at.x, 0.0, at.y);
    let strength = wave_strength(water);
    // The grid can't show shorter waves than this.
    let smallest = 2.0 * largest_scale(water.model) / f32(SIDE);
    var position = transform_point(water.model, flat);
    position.y += waves(position.xz, frame.jitter.z, strength, smallest).z;
    var previous = transform_point(water.previous_model, flat);
    previous.y += waves(previous.xz, frame.wind.z, strength, smallest).z;
    let clip = frame.view_projection * vec4f(position, 1.0);
    var out: VertexOutput;
    out.clip_position = clip;
    out.water = instance;
    out.position = position;
    out.now = clip.xyw;
    out.before = (frame.previous_view_projection * vec4f(previous, 1.0)).xyw;
    let up = cross(vec3f(water.model[0].z, water.model[1].z, water.model[2].z),
        vec3f(water.model[0].x, water.model[1].x, water.model[2].x));
    out.steep = -up.xz / max(abs(up.y), 1e-6) * sign(up.y);
    out.deep = vec2f(1000.0, 0.0);
    return out;
}

// The part of a water that moves.
fn moving(vertex: u32, instance: u32) -> VertexOutput {
    let water = waters[instance];
    let pool = pools[instance];
    let cell = vertex / 6u;
    let wide = pool.count.x - 1u;
    let corner = array(vec2u(0u, 0u), vec2u(0u, 1u), vec2u(1u, 0u), vec2u(1u, 0u), vec2u(0u, 1u),
        vec2u(1u, 1u))[vertex % 6u];
    let at = vec2i(vec2u(cell % wide, cell / wide) + corner);
    let last = vec2i(pool.count) - 1;
    // Up to the edge of the outermost columns.
    let inside = (vec2f(at) + select(vec2f(0.0), vec2f(0.5), at == last)
        - select(vec2f(0.0), vec2f(0.5), at == vec2i(0))) * pool.square;
    let across = vec2f(-pool.along.y, pool.along.x);
    let place = pool.corner + pool.along * inside.x + across * inside.y;
    let first = column(pool, at);
    let high = thousandths(columns[first]);
    let deep = thousandths(columns[first + 1u]);
    let way = thousandths(columns[first + 2u]);
    let level = pool.level + dot(pool.slope, inside);
    let strength = wave_strength(water) * calmed(deep.x);
    // At the edge of a grid that is only a part of it, as in the rest.
    let from_edge = min(at, last - at);
    let coarse = f32(pool.is_all == 0u) * saturate(1.0 - f32(min(from_edge.x, from_edge.y)) / 24.0);
    let smallest = mix(2.0 * pool.square, 2.0 * largest_scale(water.model) / f32(SIDE), coarse);
    var position = vec3f(place.x, level + high.x, place.y);
    position.y += waves(place, frame.jitter.z, strength, smallest).z;
    var previous = vec3f(place.x, level + high.y, place.y);
    previous.y += waves(place, frame.wind.z, strength, smallest).z;
    let steep = vec2f(higher(pool, at + vec2i(1, 0)) - higher(pool, at - vec2i(1, 0)),
        higher(pool, at + vec2i(0, 1)) - higher(pool, at - vec2i(0, 1))) / (2.0 * pool.square) + pool.slope;
    let clip = frame.view_projection * vec4f(position, 1.0);
    var out: VertexOutput;
    out.clip_position = clip;
    out.water = instance;
    out.position = position;
    out.now = clip.xyw;
    out.before = (frame.previous_view_projection * vec4f(previous, 1.0)).xyw;
    out.steep = pool.along * steep.x + across * steep.y;
    out.way = pool.along * way.x + across * way.y;
    out.deep = deep;
    return out;
}

// Whether the grid of a water covers a place, which then isn't drawn twice.
fn is_moving(pool: Pool, place: vec2f) -> bool {
    let away = place - pool.corner;
    let inside = vec2f(dot(away, pool.along), dot(away, vec2f(-pool.along.y, pool.along.x))) / pool.square;
    return all(inside > vec2f(0.0)) && all(inside < vec2f(pool.count) - 1.0);
}

struct Stream {
    steep: vec2f,
    foam: f32,
}

// What is small goes with the water. So that it isn't drawn out more and more, it starts again all the time, and
// another one is seen while it does.
fn stream(place: vec2f, way: vec2f, foam: f32, pixel: f32) -> Stream {
    var found: Stream;
    let fast = length(way);
    let rough = 0.3 * saturate(fast * 0.5) + 0.1 * foam;
    if rough < 0.002 && foam < 0.004 {
        return found;
    }
    for (var i = 0u; i < 2u; i++) {
        let turn = frame.jitter.z / 1.6 + f32(i) * 0.5;
        let part = fract(turn);
        let weight = 1.0 - abs(2.0 * part - 1.0);
        let moved = place - way * (part - 0.5) * 1.6 + vec2f(37.3, 17.1) * f32(i)
            + vec2f(3.7, 9.2) * (floor(turn) % 64.0);
        // Longer along the way that it goes.
        let coarse = saturate(0.4 / pixel - 1.0);
        let fine = saturate(0.14 / pixel - 1.0);
        found.steep += weight * rough * (bumps(moved * 2.5) * coarse + bumps(moved * 7.0 + 5.0) * 0.7 * fine);
        let bubbles = bump(moved * 3.0) * 0.5 + bump(moved * 8.0) * 0.3 + bump(moved * 22.0) * 0.2;
        found.foam += weight * mix(0.5, bubbles, saturate(0.5 / pixel));
    }
    // More foam fills more of the gaps.
    found.foam = smoothstep(0.0, 0.3, foam * 1.5 - 1.1 + found.foam) * saturate(foam * 5.0);
    return found;
}

struct FragmentOutput {
    @location(0) light: vec4f,
    @location(1) motion: vec2f,
}

// What is mirrored of the picture. a: how much of that is known
fn mirrored(position: vec3f, direction: vec3f, shift: f32) -> vec4f {
    var before = 0.0;
    var next = 0.15 * (0.5 + shift);
    for (var i = 0u; i < MIRROR_STEPS; i++) {
        let place = on_picture(position + direction * next);
        if place.z <= frame.slopes.z || any(place.xy <= vec2f(0.0)) || any(place.xy >= vec2f(1.0)) {
            return vec4f(0.0);
        }
        let behind = place.z - distance_below(place.xy);
        if behind > 0.0 && behind < 1.5 * (next - before) + 0.1 {
            // Closer to where it is hit.
            var near = before;
            var far = next;
            for (var turn = 0u; turn < 5u; turn++) {
                let middle = (near + far) * 0.5;
                let there = on_picture(position + direction * middle);
                if there.z > distance_below(there.xy) {
                    far = middle;
                } else {
                    near = middle;
                }
            }
            let hit = on_picture(position + direction * far);
            let edge = min(min(hit.x, 1.0 - hit.x), min(hit.y, 1.0 - hit.y));
            return vec4f(textureSampleLevel(below, linear_sampler, hit.xy, 0.0).rgb,
                saturate(edge * 12.0));
        }
        before = next;
        next *= 1.24;
    }
    return vec4f(0.0);
}

@fragment
fn fs_main(in: VertexOutput, @builtin(front_facing) front: bool) -> FragmentOutput {
    let water = waters[in.water];
    let material = materials[water.material];
    let uv = in.clip_position.xy * frame.size.zw;
    let from_camera = in.position - frame.camera_position.xyz;
    let distance = length(from_camera);
    let direction = from_camera / distance;

    if in.deep.x < 0.002 || in.deep.x > 999.0 && pools[in.water].count.x > 0u && is_moving(pools[in.water], in.position.xz) {
        discard;
    }
    let pixel = 2.0 * frame.slopes.y * frame.size.w * distance / max(abs(direction.y), 0.03);
    var steep = waves(in.position.xz, frame.jitter.z, wave_strength(water) * calmed(in.deep.x), pixel);
    let small = stream(in.position.xz, in.way, in.deep.y, pixel);
    steep += vec4f(in.steep + small.steep, 0.0, 0.0);
    var normal = normalize(vec3f(-steep.x, 1.0, -steep.y));
    // Waves that are seen from behind would mirror what is below.
    let toward = -direction * sign(-direction.y);
    normal = normalize(normal + toward * max(0.0, 0.02 - dot(normal, toward)));
    let cosine = saturate(dot(normal, toward));

    // What is seen through it.
    let surface_distance = in.now.z;
    let straight = distance / surface_distance;
    var there = uv;
    var depth = distance_below(uv);
    let bent = (frame.view * vec4f(normal - vec3f(0.0, 1.0, 0.0), 0.0)).xy;
    let shallow = saturate(depth - surface_distance);
    let moved = uv + bent * vec2f(1.0, -1.0) * shallow * 0.35
        / (surface_distance * 2.0 * frame.slopes.xy);
    if distance_below(moved) > surface_distance && all(moved > vec2f(0.0)) && all(moved < vec2f(1.0)) {
        there = moved;
        depth = distance_below(moved);
    }
    let thick = min((depth - surface_distance) * straight, 1000.0);
    var light = textureSampleLevel(below, linear_sampler, there, 0.0).rgb;
    let is_above = direction.y < 0.0;
    var own = vec3f(0.0);
    let glancing = pow(1.0 - cosine, 5.0);
    let mirrors = 0.02 + 0.98 * glancing;
    if is_above {
        let color = material.color;
        // The color that it has goes furthest through it.
        let most = max(color.r, max(color.g, color.b));
        let lost = (1.25 - color / max(most, 1e-4)) * 2.0 / max(water.clear, 0.01);
        let through = exp(-lost * thick);
        var arrives = vec3f(0.0);
        if uses(USE_SKY) {
            arrives += sky_irradiance(vec3f(0.0, 1.0, 0.0));
        }
        var sun = vec3f(0.0);
        if uses(USE_SUN) {
            sun = frame.sun_color.rgb * sun_reaches(in.position + vec3f(0.0, 0.02, 0.0), 0.0005)
                * cloud_shadow(in.position);
            arrives += sun * max(frame.sun_direction.y, 0.0);
        }
        own = color / PI * arrives * (1.0 - through) * (1.0 - mirrors);
        light *= through * (1.0 - mirrors);

        // Rough where waves are too small to be seen.
        let roughness = clamp(sqrt(sqrt(material.roughness * material.roughness
            * material.roughness * material.roughness + 2.0 * steep.w)), 0.03, 1.0);
        var away = reflect(direction, normal);
        away.y = abs(away.y) + 0.001;
        away = normalize(away);
        var seen = vec3f(0.0);
        if uses(USE_SKY) {
            seen = sky_reflection(away, roughness);
        }
        let shift = fract(52.9829189
            * fract(dot(floor(in.clip_position.xy), vec2f(0.06711056, 0.00583715))));
        let known = mirrored(in.position, away, shift);
        own += mix(seen, known.rgb, known.a) * mirrors;

        var surface: Surface;
        surface.normal = normal;
        surface.view = -direction;
        surface.roughness = max(roughness, 0.06);
        own += brdf(surface, frame.sun_direction.xyz) * sun;
        // Foam is white from all sides and hides what is below.
        own = mix(own, vec3f(0.85) / PI * arrives, small.foam);
        light *= 1.0 - small.foam;
        // It gets thin at the shore.
        let shore = smoothstep(0.0, 0.04, thick);
        light = mix(textureSampleLevel(below, linear_sampler, uv, 0.0).rgb, light, shore);
        own *= shore;
        if !uses(USE_VOLUMETRICS) {
            // Otherwise air.wgsl adds it. What is below has its fog already.
            let all = fog(vec3f(1.0), direction, distance);
            let nothing = fog(vec3f(0.0), direction, distance);
            own = own * (all - nothing) + nothing * (1.0 - (1.0 - mirrors) * through) * shore;
        }
    }
    var out: FragmentOutput;
    out.light = vec4f(light + own, 1.0);
    let now = in.now.xy / in.now.z - frame.jitter.xy;
    out.motion = (now - in.before.xy / in.before.z) * vec2f(0.5, -0.5);
    return out;
}
