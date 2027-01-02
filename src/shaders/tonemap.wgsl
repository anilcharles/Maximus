// Turns light of any brightness into colors a screen can show.

@group(0) @binding(1) var hdr: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
// How many times to double the brightness, from exposure.wgsl.
@group(0) @binding(3) var<storage, read> stops: f32;
// From film.wgsl, if it is needed.
@group(0) @binding(4) var glow: texture_2d<f32>;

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
// `white` is how bright the screen gets, compared with a white page on it. What isn't bright looks the same
// on all of them.
fn tone_map(input: vec3f, white: f32) -> vec3f {
    let start = 0.8 - 0.04;
    let desaturation = 0.15;
    let low = min(input.r, min(input.g, input.b));
    let offset = select(0.04, low - 6.25 * low * low, low < 0.08);
    let color = input - offset;
    let peak = max(color.r, max(color.g, color.b));
    if peak < start {
        return color;
    }
    let d = white - start;
    let new_peak = white - d * d / (peak + d - start);
    let gray = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return mix(color * new_peak / peak, vec3f(new_peak), gray);
}

// AgX by Troy Sobotka, which keeps bright colors from turning into flat patches: they get paler
// step by step, as on film. This version is from glsl-tone-map by Damien Seguin (MIT license,
// https://github.com/dmnsgn/glsl-tone-map), with the curve of Benjamin Wrensch.
fn film_tones(input: vec3f) -> vec3f {
    let to_wide = mat3x3f(
        0.6274, 0.0691, 0.0164,
        0.3293, 0.9195, 0.0880,
        0.0433, 0.0113, 0.8956);
    let from_wide = mat3x3f(
        1.6605, -0.1246, -0.0182,
        -0.5876, 1.1329, -0.1006,
        -0.0728, -0.0083, 1.1187);
    let inset = mat3x3f(
        0.856627153315983, 0.137318972929847, 0.11189821299995,
        0.0951212405381588, 0.761241990602591, 0.0767994186031903,
        0.0482516061458583, 0.101439036467562, 0.811302368396859);
    let outset = mat3x3f(
        1.1271005818144368, -0.1413297634984383, -0.14132976349843826,
        -0.11060664309660323, 1.157823702216272, -0.11060664309660294,
        -0.016493938717834573, -0.016493938717834257, 1.2519364065950405);
    let least = -12.47393;
    let most = 4.026069;
    let light = log2(max(inset * (to_wide * input), vec3f(1e-10)));
    let x = saturate((light - least) / (most - least));
    let x2 = x * x;
    let x4 = x2 * x2;
    let curve = 15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2
        + 0.1191 * x - 0.00232;
    return saturate(from_wide * pow(max(outset * curve, vec3f(0.0)), vec3f(2.2)));
}

// The tones of film end at the white of a page. What was brighter than that gets brighter again, step by
// step, up to what film has no room for.
fn bright_film(input: vec3f, white: f32) -> vec3f {
    let strength = log2(max(max(input.r, max(input.g, input.b)), 1e-4));
    return film_tones(input) * pow(white, smoothstep(-0.5, 4.026069, strength));
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4f {
    return shown(in, 1.0);
}

// For screens that get brighter than the white of a page.
@fragment
fn fs_bright(in: VertexOutput) -> @location(0) vec4f {
    return shown(in, frame.look[2].y);
}

fn shown(in: VertexOutput, white: f32) -> vec4f {
    let light = textureSampleLevel(hdr, linear_sampler, in.uv, 0.0);
    // Only pictures of materials have nothing behind them. An upscaler doesn't have to keep alpha.
    let alpha = select(1.0, light.a, frame.jitter.w > 0.0);
    let look = frame.look;
    var color = light.rgb;
    // The edges of a 360° picture meet, so nothing may be different there.
    let has_edges = frame.previous_jitter.w == 0.0;
    if look[0].x > 0.0 && has_edges {
        color = mix(color, textureSampleLevel(glow, linear_sampler, in.uv, 0.0).rgb, look[0].x * 0.2);
    }
    color *= frame.zenith.w;
    if uses(USE_AUTOEXPOSURE) {
        color *= exp2(stops);
    }
    color *= look[1].rgb;
    if has_edges {
        let corner = (in.uv - 0.5) * 2.0;
        color *= 1.0 - look[0].w * 0.5 * smoothstep(0.2, 2.0, dot(corner, corner));
    }
    if look[0].y != 1.0 {
        // Around a medium gray, which stays as it is.
        color = 0.18 * pow(max(color, vec3f(0.0)) / 0.18, vec3f(look[0].y));
    }
    if look[0].z != 1.0 {
        let gray = dot(color, vec3f(0.2126, 0.7152, 0.0722));
        color = max(mix(vec3f(gray), color, look[0].z), vec3f(0.0));
    }
    // Between two volumes it is in between.
    if look[2].x >= 1.0 {
        color = bright_film(color, white);
    } else if look[2].x > 0.0 {
        color = mix(tone_map(color, white), bright_film(color, white), look[2].x);
    } else {
        color = tone_map(color, white);
    }
    if look[1].a > 0.0 {
        // Two random numbers make values in the middle more likely. Least in black and white.
        seed_random(vec2u(in.clip_position.xy), frame.number);
        let noise = (random() + random() - 1.0) * look[1].a * 0.12;
        let root = sqrt(clamp(color, vec3f(0.0), vec3f(white)));
        let gray = min(dot(root, vec3f(0.2126, 0.7152, 0.0722)), 1.0);
        let grainy = root + noise * (1.0 - abs(gray * 2.0 - 1.0) * 0.7);
        color = pow(clamp(grainy, vec3f(0.0), vec3f(sqrt(white))), vec3f(2.0));
    }
    return vec4f(color, alpha);
}
