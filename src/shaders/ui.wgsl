// Draws the interface of the editor.

@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var picture_sampler: sampler;
// What the window calls the white of a page.
@group(0) @binding(3) var<uniform> white: vec4f;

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
    return linear(in.color * textureSample(picture, picture_sampler, in.uv));
}

// For pictures that are linear, and can be brighter than the white of a page.
@fragment
fn fs_bright(in: VertexOutput) -> @location(0) vec4f {
    let tint = linear(in.color);
    let color = textureSample(picture, picture_sampler, in.uv);
    return vec4f(color.rgb * tint.rgb, color.a * tint.a);
}

// Colors are sRGB, and already multiplied by their opacity. The window wants linear ones.
fn linear(color: vec4f) -> vec4f {
    let low = color.rgb / 12.92;
    let high = pow((color.rgb + 0.055) / 1.055, vec3f(2.4));
    return vec4f(select(high, low, color.rgb < vec3f(0.04045)) * white.x, color.a);
}
