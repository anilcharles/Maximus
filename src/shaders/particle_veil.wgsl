//#use particle_look
//#use particle_rays
// What particles add to the picture of the path tracer, and how much they hide, while its noise is taken away.
// The denoiser only knows surfaces, so it would take this for noise.

@group(0) @binding(1) var depth_texture: texture_depth_2d;
// rgb: light, a: how much of what is behind it is hidden
@group(0) @binding(2) var output: texture_storage_2d<rgba16float, write>;

struct Layer {
    light: vec3f,
    alpha: f32,
    distance: f32,
}
// Of more than this many, those that are the farthest away become one.
const LAYERS = 12u;

@compute @workgroup_size(8, 8)
fn draw(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= vec2u(frame.size.xy)) {
        return;
    }
    let uv = (vec2f(id.xy) + 0.5) * frame.size.zw;
    let origin = frame.camera_position.xyz;
    let direction = normalize(camera_direction(uv));
    let depth = textureLoad(depth_texture, id.xy, 0);
    var far = 1.0e5;
    if depth > 0.0 {
        far = distance(origin, world_position(uv, depth));
    }
    let pixel = 2.0 * frame.slopes.y * frame.size.w;
    var layers: array<Layer, LAYERS>;
    var count = 0u;
    var query: ray_query;
    rayQueryInitialize(&query, particle_world,
        RayDesc(RAY_FLAG_CULL_BACK_FACING, 0xffu, 0.0, far, origin, direction));
    while rayQueryProceed(&query) {
        var item = particles[rayQueryGetCandidateIntersection(&query).primitive_index / 8u];
        let kind = item.kind & 0xffu;
        // Never smaller than a pixel, but fainter instead.
        let radius = max(item.radius, pixel * 0.7 * distance(item.position, origin));
        let thin = item.radius / radius;
        item.alpha *= select(thin * thin, thin, is_line(kind));
        item.radius = radius;
        let one = passed(item, origin, direction, far);
        if one.look.alpha <= 0.0 && all(one.look.glow <= vec3f(0.0)) {
            continue;
        }
        var near = 1.0;
        if kind == SMOKE || kind == FIRE {
            near = saturate((one.distance - NEAR_PUFF) / item.radius);
        }
        let all_of_it = fog(vec3f(1.0), direction, one.distance);
        let nothing = fog(vec3f(0.0), direction, one.distance);
        let alpha = one.look.alpha * near;
        var layer = Layer(
            fog(select(item.sun, vec3f(0.0), kind == FIRE), direction, one.distance) * alpha
                + one.look.glow * near * (all_of_it - nothing),
            alpha, one.distance);
        // Into its place, from near to far
        for (var i = 0u; i < count; i++) {
            if layer.distance < layers[i].distance {
                let other = layers[i];
                layers[i] = layer;
                layer = other;
            }
        }
        if count < LAYERS {
            layers[count] = layer;
            count++;
        } else {
            let last = layers[LAYERS - 1u];
            layers[LAYERS - 1u].light = last.light + (1.0 - last.alpha) * layer.light;
            layers[LAYERS - 1u].alpha = 1.0 - (1.0 - last.alpha) * (1.0 - layer.alpha);
        }
    }
    var light = vec3f(0.0);
    var kept = 1.0;
    for (var i = 0u; i < count; i++) {
        light += kept * layers[i].light;
        kept *= 1.0 - layers[i].alpha;
    }
    textureStore(output, id.xy, vec4f(min(light, vec3f(6e4)), 1.0 - kept));
}
