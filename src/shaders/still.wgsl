// Collects a picture for Open Image Denoise, in the format of still_denoiser.rs.
//
// It can also know the color and the normal of every surface. They are averages of all samples, like
// the light. Those from the renderer have jagged edges, and made leaves and grass worse.

// The exact picture so far, as in path_trace.wgsl.
@group(0) @binding(1) var<storage, read> total: array<vec4f>;
// Red, green, blue and nothing, 16 bits each. As many pictures one after the other as there is
// room for.
@group(0) @binding(2) var<storage, read_write> output: array<vec2u>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = vec2u(frame.size.xy);
    if any(id.xy >= size) {
        return;
    }
    let index = id.y * size.x + id.x;
    let pixels = size.x * size.y;
    for (var place = index; place < arrayLength(&output); place += pixels) {
        let sum = total[place];
        // More doesn't fit into 16 bits.
        let average = min(sum.rgb / sum.w, vec3f(6e4));
        output[place] = vec2u(pack2x16float(average.rg), pack2x16float(vec2f(average.b, 0.0)));
    }
}
