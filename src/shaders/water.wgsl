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

// Must match `SIDE` in water.rs.
const SIDE = 160u;
// Set in the number of a water that is drawn as a single square.
const LIES_FLAT = 0x80000000u;
const WAVES = 9u;
const MIRROR_STEPS = 24u;
// In meters
const MIRROR_REACH = 150.0;

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) @interpolate(flat) water: u32,
    @location(1) position: vec3f,
    @location(2) now: vec3f,
    @location(3) before: vec3f,
}

struct Wave {
    // Which way it goes where the wind goes along x, times 2 pi / its length
    along: vec2f,
    // In a wind of 3 meters per second
    height: f32,
    length: f32,
    speed: f32,
    // 2 pi / its length
    per_meter: f32,
}

// Each has 0.62 times the length of the one before. They turn from the wind by sin(number * 2.4 + 0.7) * 0.9,
// are 0.0065 times as high as they are long, and as fast as in deep water: sqrt(9.81 * per_meter).
const ALL_WAVES = array<Wave, WAVES>(
    Wave(vec2f(0.584039, 0.382474), 0.058500, 9.000000, 2.616997, 0.698132),
    Wave(vec2f(1.125230, 0.042129), 0.036270, 5.580000, 3.323589, 1.126019),
    Wave(vec2f(1.462153, -1.077285), 0.022487, 3.459600, 4.220962, 1.816159),
    Wave(vec2f(1.823061, 2.292855), 0.013942, 2.144952, 5.360628, 2.929289),
    Wave(vec2f(3.641116, -3.010763), 0.008644, 1.329870, 6.808004, 4.724660),
    Wave(vec2f(7.565702, 0.911568), 0.005359, 0.824520, 8.646174, 7.620420),
    Wave(vec2f(10.702350, 6.043872), 0.003323, 0.511202, 10.980652, 12.291000),
    Wave(vec2f(12.660574, -15.254787), 0.002060, 0.316945, 13.945442, 19.824194),
    Wave(vec2f(22.711319, 22.507000), 0.001277, 0.196506, 17.710728, 31.974506),
);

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
    let ahead = normalize(frame.wind.xy);
    for (var i = 0u; i < WAVES; i++) {
        var one = ALL_WAVES[i];
        one.along = vec2f(
            ahead.x * one.along.x - ahead.y * one.along.y, ahead.y * one.along.x + ahead.x * one.along.y);
        one.height *= strength;
        let steep = one.per_meter * one.height;
        let seen = saturate(one.length / (2.0 * smallest) - 1.0);
        if seen == 0.0 {
            // Too short to be seen, which leaves only how rough it makes the water.
            found.w += steep * steep * 0.5;
            continue;
        }
        let phase = dot(one.along, place) - one.speed * time + f32(i) * 1.7;
        // Bent a little, or they would look like corrugated iron.
        let bent = phase + 0.6 * sin(dot(one.along.yx * vec2f(-0.37, 0.41), place) + f32(i));
        found += vec4f(one.along * cos(bent) * one.height, sin(bent) * one.height, 0.0) * seen;
        found.w += steep * steep * 0.5 * (1.0 - seen * seen);
    }
    return found;
}

@vertex
fn vs_main(
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
) -> VertexOutput {
    let number = instance & ~LIES_FLAT;
    let is_flat = number != instance;
    let water = waters[number];
    let side = select(SIDE, 1u, is_flat);
    let at = vec2f(vec2u(vertex % (side + 1u), vertex / (side + 1u))) / f32(side) - 0.5;
    let flat = vec3f(at.x, 0.0, at.y);
    let strength = select(wave_strength(water), 0.0, is_flat);
    // The grid can't show shorter waves than this.
    let smallest = 2.0 * largest_scale(water.model) / f32(SIDE);
    var position = transform_point(water.model, flat);
    position.y += waves(position.xz, frame.jitter.z, strength, smallest).z;
    var previous = transform_point(water.previous_model, flat);
    previous.y += waves(previous.xz, frame.wind.z, strength, smallest).z;
    let clip = frame.view_projection * vec4f(position, 1.0);
    var out: VertexOutput;
    out.clip_position = clip;
    out.water = number;
    out.position = position;
    out.now = clip.xyw;
    out.before = (frame.previous_view_projection * vec4f(previous, 1.0)).xyw;
    return out;
}

struct FragmentOutput {
    @location(0) light: vec4f,
    @location(1) motion: vec2f,
}

// The same as `on_picture` for a point on a ray.
fn along_picture(start: vec4f, along: vec4f, distance: f32) -> vec3f {
    let clip = start + along * distance;
    return vec3f(clip.xy / clip.w * vec2f(0.5, -0.5) + 0.5, clip.w);
}

// What is mirrored of the picture. a: how much of that is known. `pixel` is how wide one is there.
fn mirrored(position: vec3f, direction: vec3f, shift: f32, pixel: f32) -> vec4f {
    let start = frame.view_projection * vec4f(position, 1.0);
    let along = frame.view_projection * vec4f(direction, 0.0);
    var before = 0.0;
    // Shorter steps would stay within a few pixels.
    var next = max(0.15, 3.0 * pixel) * (0.5 + shift);
    for (var i = 0u; i < MIRROR_STEPS && next < MIRROR_REACH; i++) {
        let place = along_picture(start, along, next);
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
                let there = along_picture(start, along, middle);
                if there.z > distance_below(there.xy) {
                    far = middle;
                } else {
                    near = middle;
                }
            }
            let hit = along_picture(start, along, far);
            let edge = min(min(hit.x, 1.0 - hit.x), min(hit.y, 1.0 - hit.y));
            return vec4f(textureSampleLevel(below, linear_sampler, hit.xy, 0.0).rgb,
                saturate(edge * 12.0));
        }
        before = next;
        next *= 1.33;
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

    let pixel = 2.0 * frame.slopes.y * frame.size.w * distance / max(abs(direction.y), 0.03);
    let steep = waves(in.position.xz, frame.jitter.z, wave_strength(water), pixel);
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
        let known = mirrored(
            in.position, away, shift, 2.0 * frame.slopes.y * frame.size.w * distance);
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
