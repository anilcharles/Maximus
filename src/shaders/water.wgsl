//#use clouds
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
// What the water mirrors of the picture, from `fs_mirror`. Or a single pixel, to look for it here.
@group(0) @binding(9) var mirror: texture_2d<f32>;

// Must match `SIDE` in water.rs.
const SIDE = 160u;
const WAVES = 9u;
const MIRROR_STEPS = 24u;

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) @interpolate(flat) water: u32,
    @location(1) position: vec3f,
    @location(2) now: vec3f,
    @location(3) before: vec3f,
}

struct Wave {
    // Which way it goes, times 2 pi / its length
    along: vec2f,
    height: f32,
    length: f32,
    speed: f32,
}

// Longer ones first. They go with the wind, more or less.
// `ahead` is where the wind goes, in radians.
fn wave(number: u32, length: f32, ahead: f32, strength: f32) -> Wave {
    let turn = ahead + sin(f32(number) * 2.4 + 0.7) * 0.9;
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
    let ahead = atan2(frame.wind.y, frame.wind.x);
    var length_now = 9.0 / 0.62;
    for (var i = 0u; i < WAVES; i++) {
        length_now *= 0.62;
        let one = wave(i, length_now, ahead, strength);
        let seen = saturate(one.length / (2.0 * smallest) - 1.0);
        if seen == 0.0 {
            // Too short to be seen, which leaves only how rough it makes the water.
            let steep = length(one.along) * one.height;
            found.w += steep * steep * 0.5;
            continue;
        }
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
    return out;
}

struct FragmentOutput {
    @location(0) light: vec4f,
    @location(1) motion: vec2f,
}

fn sun_reaches(position: vec3f) -> f32 {
    if !uses(USE_SHADOWS) {
        return 1.0;
    }
    for (var i = 0u; i < CASCADES; i++) {
        let clip = (views[i + 1u].view_projection * vec4f(position, 1.0)).xyz;
        let place = clip.xy * vec2f(0.5, -0.5) + 0.5;
        if all(place > vec2f(0.004)) && all(place < vec2f(0.996)) && clip.z < 1.0 {
            return textureSampleCompareLevel(shadow_map, shadow_sampler, place, i, clip.z + 0.0005);
        }
    }
    return 1.0;
}

fn distance_below(uv: vec2f) -> f32 {
    let size = vec2f(textureDimensions(depth_below));
    let pixel = vec2u(clamp(uv * size, vec2f(0.0), size - 1.0));
    return view_distance(textureLoad(depth_below, pixel, 0));
}

// xy: the place in the picture, z: how far away
fn on_picture(position: vec3f) -> vec3f {
    let clip = frame.view_projection * vec4f(position, 1.0);
    return vec3f(clip.xy / clip.w * vec2f(0.5, -0.5) + 0.5, clip.w);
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
        next *= 1.33;
    }
    return vec4f(0.0);
}

// Up, where the waves tell light to go, and w: how much of their steepness is too small to be seen.
fn direction_of_waves(water: Object, position: vec3f, distance: f32, direction: vec3f) -> vec4f {
    let pixel = 2.0 * frame.slopes.y * frame.size.w * distance / max(abs(direction.y), 0.03);
    let steep = waves(position.xz, frame.jitter.z, wave_strength(water), pixel);
    let normal = normalize(vec3f(-steep.x, 1.0, -steep.y));
    // Waves that are seen from behind would mirror what is below.
    let toward = -direction * sign(-direction.y);
    return vec4f(normalize(normal + toward * max(0.0, 0.02 - dot(normal, toward))), steep.w);
}

fn mirrored_way(direction: vec3f, normal: vec3f) -> vec3f {
    var away = reflect(direction, normal);
    away.y = abs(away.y) + 0.001;
    return normalize(away);
}

fn shift_of(pixel: vec2f) -> f32 {
    return fract(52.9829189 * fract(dot(floor(pixel), vec2f(0.06711056, 0.00583715))));
}

// Finds what the water mirrors, at half the size of the picture.
@fragment
fn fs_mirror(in: VertexOutput) -> @location(0) vec4f {
    let from_camera = in.position - frame.camera_position.xyz;
    let distance = length(from_camera);
    let direction = from_camera / distance;
    // Seen from below, it mirrors nothing. Something in front of it hides it.
    if direction.y >= 0.0 || distance_below(in.clip_position.xy / vec2f(half_size())) < in.now.z * 0.98 {
        discard;
    }
    let normal = direction_of_waves(waters[in.water], in.position, distance, direction).xyz;
    return mirrored(in.position, mirrored_way(direction, normal), shift_of(in.clip_position.xy));
}

// The size of what `fs_mirror` draws on. Must match water.rs.
fn half_size() -> vec2u {
    return (vec2u(frame.size.xy) + 1u) / 2u;
}

// Reads what `fs_mirror` found, between the pixels that have some water.
fn known_mirror(uv: vec2f) -> vec4f {
    let size = vec2i(textureDimensions(mirror));
    let place = uv * vec2f(size) - 0.5;
    let first = vec2i(floor(place));
    let part = fract(place);
    var sum = vec4f(0.0);
    var weight = 0.0;
    for (var i = 0; i < 4; i++) {
        let corner = vec2i(i & 1, i >> 1u);
        let found = textureLoad(mirror, clamp(first + corner, vec2i(0), size - 1), 0);
        // Less than 0 where there is no water.
        if found.a >= 0.0 {
            let side = mix(1.0 - part, part, vec2f(corner));
            let own = side.x * side.y + 1e-4;
            // Where nothing is known, the color counts for nothing.
            sum += vec4f(found.rgb * found.a, found.a) * own;
            weight += own;
        }
    }
    if sum.a <= 0.0 {
        return vec4f(0.0);
    }
    return vec4f(sum.rgb / sum.a, sum.a / weight);
}

@fragment
fn fs_main(in: VertexOutput, @builtin(front_facing) front: bool) -> FragmentOutput {
    let water = waters[in.water];
    let material = materials[water.material];
    let uv = in.clip_position.xy * frame.size.zw;
    let from_camera = in.position - frame.camera_position.xyz;
    let distance = length(from_camera);
    let direction = from_camera / distance;

    let steep = direction_of_waves(water, in.position, distance, direction);
    let normal = steep.xyz;
    let toward = -direction * sign(-direction.y);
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
            sun = frame.sun_color.rgb * sun_reaches(in.position + vec3f(0.0, 0.02, 0.0))
                * cloud_shadow(in.position);
            arrives += sun * max(frame.sun_direction.y, 0.0);
        }
        own = color / PI * arrives * (1.0 - through) * (1.0 - mirrors);
        light *= through * (1.0 - mirrors);

        // Rough where waves are too small to be seen.
        let roughness = clamp(sqrt(sqrt(material.roughness * material.roughness
            * material.roughness * material.roughness + 2.0 * steep.w)), 0.03, 1.0);
        let away = mirrored_way(direction, normal);
        var seen = vec3f(0.0);
        if uses(USE_SKY) {
            seen = sky_reflection(away, roughness);
        }
        var known: vec4f;
        if textureDimensions(mirror).x > 1u {
            known = known_mirror(uv);
        } else {
            known = mirrored(in.position, away, shift_of(in.clip_position.xy));
        }
        own += mix(seen, known.rgb, known.a) * mirrors;

        var surface: Surface;
        surface.normal = normal;
        surface.view = -direction;
        surface.roughness = max(roughness, 0.06);
        own += brdf(surface, frame.sun_direction.xyz) * sun;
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
