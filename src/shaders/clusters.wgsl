// Finds the lamps that reach each part of what the camera sees.
//
// The view is cut into blocks: tiles across the picture, and slices into the distance. Each
// block gets one bit for every lamp. From "Clustered Deferred and Forward Shading" (Olsson et
// al., 2012), with bits instead of lists so that no block can run out of room.

@group(0) @binding(1) var<storage, read> lights: array<Light>;
@group(0) @binding(2) var<storage, read_write> clusters: array<u32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= CLUSTERS.x * CLUSTERS.y * CLUSTERS.z {
        return;
    }
    let place = vec3u(
        id.x % CLUSTERS.x,
        (id.x / CLUSTERS.x) % CLUSTERS.y,
        id.x / (CLUSTERS.x * CLUSTERS.y),
    );
    // A box around the block, as seen from the camera.
    let near = cluster_distance(place.z);
    let far = cluster_distance(place.z + 1u);
    let rise = vec2f(0.0, frame.previous_jitter.z);
    let a = (vec2f(place.xy) / vec2f(CLUSTERS.xy) * 2.0 - 1.0) * frame.slopes.xy - rise;
    let b = (vec2f(place.xy + 1u) / vec2f(CLUSTERS.xy) * 2.0 - 1.0) * frame.slopes.xy - rise;
    let low = min(a * near, a * far);
    let high = max(b * near, b * far);

    let middle = 0.5 * vec3f(low + high, near + far);
    let radius = 0.5 * length(vec3f(high - low, far - near));

    let words = cluster_words();
    for (var word = 0u; word < words; word++) {
        var bits = 0u;
        let first = word * 32u;
        for (var i = first; i < min(first + 32u, frame.light_count); i++) {
            // x: right, y: down, z: away from the camera
            let center = (frame.view * vec4f(lights[i].position, 1.0)).xyz * vec3f(1.0, -1.0, -1.0);
            let nearest = clamp(center, vec3f(low, near), vec3f(high, far));
            let offset = center - nearest;
            let direction = (frame.view * vec4f(lights[i].direction, 0.0)).xyz * vec3f(1.0, -1.0, -1.0);
            if dot(offset, offset) < lights[i].range * lights[i].range
                && !is_beside_lamp(lights[i], direction, middle - center, radius) {
                bits |= 1u << (i - first);
            }
        }
        clusters[id.x * words + word] = bits;
    }
}
