// How much of an evenly lit surrounding a glossy surface reflects, for each viewing angle (x)
// and roughness (y). The result is color * x + y. From "Real Shading in Unreal Engine 4"
// (Karis, SIGGRAPH 2013 course notes), sampled with the functions in common.wgsl.

@group(0) @binding(1) var table: texture_storage_2d<rgba16float, write>;

const SAMPLES = 512u;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = vec2f(textureDimensions(table));
    let uv = (vec2f(id.xy) + 0.5) / size;
    let n_v = uv.x;
    let alpha = ggx_alpha(uv.y);
    let view = vec3f(sqrt(1.0 - n_v * n_v), 0.0, n_v);
    // The uniform is always bound, but nothing in it changes the table.
    seed_random(id.xy, frame.number * 0u);
    var sum = vec2f(0.0);
    for (var i = 0u; i < SAMPLES; i++) {
        let half_way = visible_normal(view, vec2f(alpha), random2());
        let light = reflect(-view, half_way);
        if light.z <= 0.0 {
            continue;
        }
        // brdf / probability, without the Fresnel term: G2 / G1.
        let a2 = alpha * alpha;
        let g1 = 2.0 * n_v / (n_v + sqrt(a2 + (1.0 - a2) * n_v * n_v));
        let weight = ggx_visibility(light.z, n_v, alpha) * 4.0 * light.z * n_v / g1;
        let edge = pow(1.0 - saturate(dot(view, half_way)), 5.0);
        sum += vec2f(1.0 - edge, edge) * weight;
    }
    textureStore(table, id.xy, vec4f(sum / f32(SAMPLES), 0.0, 1.0));
}
