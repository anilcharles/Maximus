// Collects a picture for Open Image Denoise, in the format of still_denoiser.rs.
//
// It could also know the color and the normal of every surface. But those from the renderer have
// jagged edges, and with them leaves and grass came out worse than without.

// The exact picture so far, as in path_trace.wgsl.
@group(0) @binding(1) var<storage, read> total: array<vec4f>;
// Red, green, blue and nothing, 16 bits each.
@group(0) @binding(2) var<storage, read_write> output: array<vec2u>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = vec2u(frame.size.xy);
    if any(id.xy >= size) {
        return;
    }
    let index = id.y * size.x + id.x;
    let sum = total[index];
    // More doesn't fit into 16 bits.
    let light = min(sum.rgb / sum.w, vec3f(6e4));
    output[index] = vec2u(pack2x16float(light.rg), pack2x16float(vec2f(light.b, 0.0)));
}
