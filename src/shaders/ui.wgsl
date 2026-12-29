// Draws the interface of the editor.

@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var picture_sampler: sampler;

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
}

@vertex
fn vs_main(
    @location(0) position: vec2f,
    @location(1) uv: vec2f,
    @location(2) color: vec4f,
) -> VertexOutput {
    return VertexOutput(vec4f(position, 0.0, 1.0), uv, color);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4f {
    // Colors are sRGB, and already multiplied by their opacity. The window wants linear ones.
    let color = in.color * textureSample(picture, picture_sampler, in.uv);
    let low = color.rgb / 12.92;
    let high = pow((color.rgb + 0.055) / 1.055, vec3f(2.4));
    return vec4f(select(high, low, color.rgb < vec3f(0.04045)), color.a);
}
