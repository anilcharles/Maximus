// Turns light of any brightness into colors a screen can show.

@group(0) @binding(1) var hdr: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
// How many times to double the brightness, from exposure.wgsl.
@group(0) @binding(3) var<storage, read> stops: f32;

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    // One triangle that covers the whole picture.
    let uv = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    var out: VertexOutput;
    out.clip_position = vec4f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

// The Khronos PBR Neutral tone mapper, Apache-2.0:
// https://github.com/KhronosGroup/ToneMapping
fn tone_map(input: vec3f) -> vec3f {
    let start = 0.8 - 0.04;
    let desaturation = 0.15;
    let low = min(input.r, min(input.g, input.b));
    let offset = select(0.04, low - 6.25 * low * low, low < 0.08);
    let color = input - offset;
    let peak = max(color.r, max(color.g, color.b));
    if peak < start {
        return color;
    }
    let d = 1.0 - start;
    let new_peak = 1.0 - d * d / (peak + d - start);
    let gray = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return mix(color * new_peak / peak, vec3f(new_peak), gray);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4f {
    let light = textureSampleLevel(hdr, linear_sampler, in.uv, 0.0);
    // Only pictures of materials have nothing behind them. An upscaler doesn't have to keep alpha.
    let alpha = select(1.0, light.a, frame.jitter.w > 0.0);
    var exposure = frame.zenith.w;
    if uses(USE_AUTOEXPOSURE) {
        exposure *= exp2(stops);
    }
    return vec4f(tone_map(light.rgb * exposure), alpha);
}
