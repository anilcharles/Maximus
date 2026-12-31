// The glow of bright things, for film.rs.
//
// The picture is made smaller and smaller, and then larger again, which spreads its light. From "Next
// Generation Post Processing in Call of Duty: Advanced Warfare" (Jimenez, 2014).

@group(0) @binding(1) var input: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(0) @binding(3) var output: texture_storage_2d<rgba16float, write>;
// The smaller version, with the light of all that are smaller still.
@group(0) @binding(4) var wide: texture_2d<f32>;

fn brightness(color: vec3f) -> f32 {
    return dot(color, vec3f(0.2126, 0.7152, 0.0722));
}

fn at(uv: vec2f, x: f32, y: f32) -> vec3f {
    let texel = 1.0 / vec2f(textureDimensions(input));
    // Nothing endless, or it would spread over everything.
    return clamp(
        textureSampleLevel(input, linear_sampler, uv + vec2f(x, y) * texel, 0.0).rgb,
        vec3f(0.0), vec3f(1.0e4));
}

// Five overlapping squares of four places. With `calm`, a square with a single bright pixel counts for
// less, or it would flicker.
fn smaller(id: vec2u, calm: bool) -> vec3f {
    let uv = (vec2f(id) + 0.5) / vec2f(textureDimensions(output));
    let center = at(uv, 0.0, 0.0);
    let left = at(uv, -2.0, 0.0);
    let right = at(uv, 2.0, 0.0);
    let up = at(uv, 0.0, -2.0);
    let down = at(uv, 0.0, 2.0);
    var squares = array<vec3f, 5>(
        (at(uv, -1.0, -1.0) + at(uv, 1.0, -1.0) + at(uv, -1.0, 1.0) + at(uv, 1.0, 1.0)) * 0.25,
        (at(uv, -2.0, -2.0) + up + left + center) * 0.25,
        (up + at(uv, 2.0, -2.0) + center + right) * 0.25,
        (left + center + at(uv, -2.0, 2.0) + down) * 0.25,
        (center + right + down + at(uv, 2.0, 2.0)) * 0.25,
    );
    var sum = vec3f(0.0);
    var total = 0.0;
    for (var i = 0; i < 5; i++) {
        var weight = select(0.125, 0.5, i == 0);
        if calm {
            weight /= 1.0 + brightness(squares[i]);
        }
        sum += squares[i] * weight;
        total += weight;
    }
    return sum / total;
}

@compute @workgroup_size(8, 8)
fn shrink_first(@builtin(global_invocation_id) id: vec3u) {
    if all(id.xy < textureDimensions(output)) {
        textureStore(output, id.xy, vec4f(smaller(id.xy, true), 1.0));
    }
}

@compute @workgroup_size(8, 8)
fn shrink(@builtin(global_invocation_id) id: vec3u) {
    if all(id.xy < textureDimensions(output)) {
        textureStore(output, id.xy, vec4f(smaller(id.xy, false), 1.0));
    }
}

@compute @workgroup_size(8, 8)
fn spread(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= textureDimensions(output)) {
        return;
    }
    let uv = (vec2f(id.xy) + 0.5) / vec2f(textureDimensions(output));
    let texel = 1.0 / vec2f(textureDimensions(wide));
    var light = vec3f(0.0);
    for (var y = -1; y < 2; y++) {
        for (var x = -1; x < 2; x++) {
            let weight = f32((2 - abs(x)) * (2 - abs(y))) / 16.0;
            let there = uv + vec2f(f32(x), f32(y)) * texel;
            light += textureSampleLevel(wide, linear_sampler, there, 0.0).rgb * weight;
        }
    }
    let sharp = textureLoad(input, id.xy, 0).rgb;
    textureStore(output, id.xy, vec4f(mix(sharp, light, 0.65), 1.0));
}
