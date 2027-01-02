// Chooses some of the lamps that reach each block of the view, more likely those that shine brightly
// there. So a pixel doesn't have to look at all of them, however many there are.

@group(0) @binding(1) var<storage, read> lights: array<Light>;
@group(0) @binding(2) var<storage, read> clusters: array<u32>;
// x: a lamp, plus 1, or 0 if none reaches the block. y: how many lamps it stands for, as a float.
@group(0) @binding(3) var<storage, read_write> choices: array<vec2u>;

// The block, as seen from the camera. x: right, y: down, z: away from it
var<private> low: vec3f;
var<private> high: vec3f;

// About how brightly a lamp shines in the block. Never zero, or its light would be missing.
fn importance(index: u32) -> f32 {
    let light = lights[index];
    let center = (frame.view * vec4f(light.position, 1.0)).xyz * vec3f(1.0, -1.0, -1.0);
    let nearest = distance(center, clamp(center, low, high));
    // Close to a lamp, a block is larger than the bright place around it.
    let typical = max(nearest, 0.25 * distance(low, high));
    let bright = dot(light.color, vec3f(0.2126, 0.7152, 0.0722));
    return max(bright, 1e-6) * falloff(min(typical, 0.9 * light.range), light.range);
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let cluster = id.x;
    if cluster >= CLUSTERS.x * CLUSTERS.y * CLUSTERS.z {
        return;
    }
    let place = vec3u(
        cluster % CLUSTERS.x,
        (cluster / CLUSTERS.x) % CLUSTERS.y,
        cluster / (CLUSTERS.x * CLUSTERS.y),
    );
    let near = cluster_distance(place.z);
    let far = min(cluster_distance(place.z + 1u), 2.0 * CLUSTER_FAR);
    let rise = vec2f(0.0, frame.previous_jitter.z);
    let a = (vec2f(place.xy) / vec2f(CLUSTERS.xy) * 2.0 - 1.0) * frame.slopes.xy - rise;
    let b = (vec2f(place.xy + 1u) / vec2f(CLUSTERS.xy) * 2.0 - 1.0) * frame.slopes.xy - rise;
    low = vec3f(min(a * near, a * far), near);
    high = vec3f(max(b * near, b * far), far);

    let words = cluster_words();
    var sum = 0.0;
    for (var word = 0u; word < words; word++) {
        var bits = clusters[cluster * words + word];
        while bits != 0u {
            sum += importance(word * 32u + firstTrailingBit(bits));
            bits &= bits - 1u;
        }
    }
    // All at once with a single random number: each lamp is chosen as often as its part of the sum.
    seed_random(vec2u(cluster, 7u), frame.number);
    let step = sum / f32(CHOICES);
    let first = random();
    var passed = 0.0;
    var count = 0u;
    for (var word = 0u; word < words; word++) {
        var bits = clusters[cluster * words + word];
        while bits != 0u {
            let index = word * 32u + firstTrailingBit(bits);
            bits &= bits - 1u;
            let own = importance(index);
            passed += own;
            while count < CHOICES && (f32(count) + first) * step < passed {
                choices[cluster * CHOICES + count] = vec2u(index + 1u, bitcast<u32>(sum / own));
                count++;
            }
        }
    }
    // Rounding can leave the last ones out.
    for (; count < CHOICES; count++) {
        choices[cluster * CHOICES + count] = vec2u(0u);
    }
}
