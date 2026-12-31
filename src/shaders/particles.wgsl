//#use clouds
// Draws smoke, dust and sparks on the lit picture. particles.rs finds where they are.

// Must match `Particle` in particles.rs.
struct Particle {
    position: vec3f,
    radius: f32,
    // Where it was a moment ago
    tail: vec3f,
    kind: u32,
    alpha: f32,
    // In seconds for smoke. For sparks, how much of their life is over.
    age: f32,
    seed: f32,
    material: u32,
}

@group(0) @binding(1) var<storage, read> particles: array<Particle>;
@group(0) @binding(2) var<storage, read> materials: array<Material>;
@group(0) @binding(3) var<storage, read> lights: array<Light>;
@group(0) @binding(4) var depth_texture: texture_depth_2d;
@group(0) @binding(5) var linear_sampler: sampler;
@group(0) @binding(6) var<uniform> views: array<View, VIEWS>;
@group(0) @binding(7) var shadow_map: texture_depth_2d_array;
@group(0) @binding(8) var shadow_sampler: sampler_comparison;
// How air.wgsl added up the fog
@group(0) @binding(9) var fog_cells: texture_3d<f32>;

const SMOKE = 0u;
const DUST = 1u;
const SPARKS = 2u;
// Only the first lamps shine on them.
const LAMPS = 64u;

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    // From -1 to 1
    @location(0) place: vec2f,
    @location(1) @interpolate(flat) particle: u32,
    @location(2) distance: f32,
    // What comes from everywhere, and from the sun
    @location(3) @interpolate(flat) around: vec3f,
    @location(4) @interpolate(flat) sun: vec3f,
    // Towards the sun, as seen: right, up and towards the viewer
    @location(5) @interpolate(flat) sun_side: vec3f,
    @location(6) @interpolate(flat) alpha: f32,
    // The light of the fog before it, and how much shines through that
    @location(7) @interpolate(flat) fog: vec4f,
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

// How much light goes on in a direction, for light that arrives with this cosine. 1 is as much as all
// around.
fn onward(cosine: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / pow(1.0 + g2 - 2.0 * g * cosine, 1.5);
}

// Must match `NEAREST` and `FARTHEST` in air.wgsl.
const FOG_NEAREST = 0.5;
const FOG_FARTHEST = 400.0;

fn fog_before(uv: vec2f, direction: vec3f, distance: f32) -> vec4f {
    if !uses(USE_VOLUMETRICS) {
        let light = fog(vec3f(0.0), direction, distance);
        return vec4f(light, saturate(fog(vec3f(1.0), direction, distance).g - light.g));
    }
    let deep = f32(textureDimensions(fog_cells).z);
    let slice = log(max(distance, FOG_NEAREST) / FOG_NEAREST) / log(FOG_FARTHEST / FOG_NEAREST);
    let place = clamp(slice, 0.0, 1.0) - 0.5 / deep;
    let at = vec3f(uv, max(place, 0.5 / deep));
    return textureSampleLevel(fog_cells, linear_sampler, at, 0.0);
}

@vertex
fn vs_main(
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) index: u32,
) -> VertexOutput {
    let particle = particles[index];
    let corner = array(vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(-1.0, 1.0), vec2f(-1.0, 1.0),
        vec2f(1.0, -1.0), vec2f(1.0, 1.0))[vertex];
    let right = vec3f(frame.view[0].x, frame.view[1].x, frame.view[2].x);
    let up = vec3f(frame.view[0].y, frame.view[1].y, frame.view[2].y);
    let back = vec3f(frame.view[0].z, frame.view[1].z, frame.view[2].z);
    let from_camera = particle.position - frame.camera_position.xyz;
    let distance = max(length(from_camera), 1e-3);
    let direction = from_camera / distance;

    // Never smaller than a pixel, but fainter instead.
    let pixel = 2.0 * frame.slopes.y * frame.size.w * distance;
    var radius = max(particle.radius, pixel * 0.7);
    var alpha = particle.alpha * particle.radius / radius;
    var position: vec3f;
    if particle.kind == SPARKS {
        let way = particle.tail - particle.position;
        let side = cross(way, direction);
        let across = select(right, normalize(side), dot(side, side) > 1e-10);
        let along = normalize(cross(direction, across));
        let end = select(particle.position, particle.tail, corner.y < 0.0);
        let toward = select(1.0, -1.0, dot(along, way) > 0.0);
        position = end + across * corner.x * radius + along * corner.y * toward * radius;
    } else {
        alpha *= particle.radius / radius;
        if particle.kind == SMOKE {
            // Not suddenly gone when the camera goes through it.
            alpha *= saturate((distance - NEAR_SMOKE) / particle.radius);
        }
        position = particle.position + (right * corner.x + up * corner.y) * radius;
    }

    var out: VertexOutput;
    out.clip_position = frame.view_projection * vec4f(position, 1.0);
    out.place = corner;
    out.particle = index;
    out.distance = out.clip_position.w;
    out.alpha = alpha;
    let clip = frame.view_projection * vec4f(particle.position, 1.0);
    let uv = clip.xy / max(clip.w, 1e-3) * vec2f(0.5, -0.5) + 0.5;
    out.fog = fog_before(saturate(uv), direction, distance);
    if particle.kind == SPARKS {
        return out;
    }
    var around = vec3f(0.0);
    if uses(USE_SKY) {
        around = (sky_irradiance(vec3f(0.0, 1.0, 0.0)) + sky_irradiance(vec3f(0.0, -1.0, 0.0))) * 0.5;
    }
    if uses(USE_LIGHTS) {
        for (var i = 0u; i < min(frame.light_count, LAMPS); i++) {
            let light = lights[i];
            let way = light.position - particle.position;
            // Inside of smoke, a lamp isn't endlessly bright.
            let away = max(length(way), particle.radius * 0.5 + 0.05);
            if away < light.range {
                let cosine = dot(direction, normalize(way));
                around += light.color * falloff(away, light.range) * 0.5 * onward(cosine, 0.35);
            }
        }
    }
    out.around = around;
    if uses(USE_SUN) {
        let cosine = dot(direction, frame.sun_direction.xyz);
        let g = select(0.35, 0.6, particle.kind == DUST);
        out.sun = frame.sun_color.rgb * sun_reaches(particle.position)
            * cloud_shadow(particle.position) * onward(cosine, g) * 0.5;
    }
    let sun = frame.sun_direction.xyz;
    out.sun_side = vec3f(dot(right, sun), dot(up, sun), dot(back, sun));
    return out;
}

const NEAR_SMOKE = 0.1;

fn chance(cell: vec3f) -> f32 {
    var p = fract(cell * vec3f(0.1031, 0.1030, 0.0973));
    p += dot(p, p.yzx + 33.33);
    return fract((p.x + p.y) * p.z);
}

fn noise(place: vec3f) -> f32 {
    let cell = floor(place);
    let part = fract(place);
    let soft = part * part * (3.0 - 2.0 * part);
    var sum = 0.0;
    for (var i = 0u; i < 8u; i++) {
        let corner = vec3f(vec3u(i & 1u, (i >> 1u) & 1u, i >> 2u));
        let share = mix(1.0 - soft, soft, corner);
        sum += chance(cell + corner) * share.x * share.y * share.z;
    }
    return sum;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4f {
    let particle = particles[in.particle];
    let color = materials[particle.material].color;
    let behind = view_distance(textureLoad(depth_texture, vec2u(in.clip_position.xy), 0));
    if behind <= in.distance && particle.kind != SMOKE {
        discard;
    }
    if particle.kind == SPARKS {
        let shape = 1.0 - in.place.x * in.place.x;
        // White hot at first, and nearly black in the end.
        let cooling = 1.0 - particle.age;
        let hot = mix(color, vec3f(1.0), 0.6 * cooling * cooling * cooling);
        let light = hot * 60.0 * cooling * cooling;
        return vec4f(light * shape * in.alpha * in.fog.a, 0.0);
    }
    let middle = dot(in.place, in.place);
    if middle >= 1.0 {
        discard;
    }
    let ball = sqrt(1.0 - middle);
    if particle.kind == DUST {
        // They glitter, so they are brighter than a wall of the same color.
        let light = color / PI * (in.around + in.sun) * 3.0;
        let alpha = in.alpha * ball;
        return vec4f((light * in.fog.a + in.fog.rgb) * alpha, alpha);
    }
    // Turned, so that no two look alike.
    let turn = particle.seed * 40.0 + particle.age * (particle.seed - 0.5);
    let turned = vec2f(in.place.x * cos(turn) - in.place.y * sin(turn),
        in.place.x * sin(turn) + in.place.y * cos(turn));
    let place = vec3f(turned * 1.8, particle.seed * 91.0 + particle.age * 0.35);
    let wisps = noise(place) * 0.55 + noise(place * 2.1 + 7.0) * 0.3 + noise(place * 4.3) * 0.15;
    let thick = ball * ball * smoothstep(0.25, 0.75, wisps + ball * 0.35 - 0.15);
    // Where it meets something, there is no hard edge.
    let soft = saturate((behind - in.distance) / (particle.radius * 0.7) + 0.1);
    if behind <= in.distance - particle.radius * 0.1 || soft <= 0.0 {
        discard;
    }
    let alpha = saturate(in.alpha * thick * soft * 1.3);
    // Round, and brighter towards the sun.
    let normal = normalize(vec3f(in.place + (wisps - 0.5) * 0.8, ball + 0.2));
    let lit = 0.35 + 0.65 * saturate(dot(normal, in.sun_side) * 0.6 + 0.4);
    let light = color / PI * (in.around + in.sun * lit * 2.0);
    return vec4f((light * in.fog.a + in.fog.rgb) * alpha, alpha);
}
