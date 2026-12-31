// Makes noise for clouds that repeats in each direction. r: large billows. gba: smaller and smaller ones.

@group(0) @binding(1) var output: texture_storage_3d<rgba8unorm, write>;

fn random3(cell: vec3i, period: i32) -> vec3f {
    let c = vec3u(((cell % period) + period) % period);
    var h = vec3u(c.x * 1597334673u, c.y * 3812015801u, c.z * 2798796415u);
    let mixed = h.x ^ h.y ^ h.z ^ u32(period) * 747796405u;
    h = vec3u(mixed, mixed * 48271u + 11u, mixed * 69621u + 7u);
    h ^= h >> vec3u(15u);
    h *= 2246822519u;
    h ^= h >> vec3u(13u);
    return vec3f(h & vec3u(0xffffffu)) / f32(0xffffff);
}

// 1 at the middle of a cell, and less further away. "A Cellular Texture Basis Function" (Worley, 1996).
fn billows(place: vec3f, period: i32) -> f32 {
    let p = place * f32(period);
    let cell = vec3i(floor(p));
    var nearest = 1.0;
    for (var i = 0; i < 27; i++) {
        let other = cell + vec3i(i % 3, (i / 3) % 3, i / 9) - 1;
        let away = vec3f(other) + random3(other, period) - p;
        nearest = min(nearest, dot(away, away));
    }
    return 1.0 - sqrt(nearest);
}

fn smooth_noise(place: vec3f, period: i32) -> f32 {
    let p = place * f32(period);
    let cell = vec3i(floor(p));
    let f = fract(p);
    let t = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    var sum = 0.0;
    for (var i = 0; i < 8; i++) {
        let corner = vec3i(i & 1, (i >> 1u) & 1, i >> 2u);
        let slope = random3(cell + corner, period) * 2.0 - 1.0;
        let w = mix(1.0 - t, t, vec3f(corner));
        sum += w.x * w.y * w.z * dot(slope, f - vec3f(corner));
    }
    return sum;
}

@compute @workgroup_size(4, 4, 4)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let place = (vec3f(id) + 0.5) / vec3f(textureDimensions(output));
    var soft = 0.0;
    var weight = 0.5;
    for (var octave = 0; octave < 4; octave++) {
        soft += weight * smooth_noise(place, 4 << u32(octave));
        weight *= 0.5;
    }
    let small = vec3f(billows(place, 6), billows(place, 12), billows(place, 24));
    let large = small.x * 0.625 + small.y * 0.25 + small.z * 0.125;
    let low = saturate(0.5 + soft * 1.1);
    let joined = saturate(low * 0.6 + large * 0.55);
    textureStore(output, id, vec4f(joined, small));
}
