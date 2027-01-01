// The vertices of clusters, for the shaders that draw them.

// Must match `ClusterVertex` in virtualized_geometry.rs.
struct ClusterVertex {
    x: f32,
    y: f32,
    z: f32,
    // Three numbers from -1 to 1 in 10 bits each.
    normal: u32,
    u: f32,
    v: f32,
}

fn unpack_direction(packed: u32) -> vec3f {
    let signed = vec3i(
        extractBits(bitcast<i32>(packed), 0u, 10u),
        extractBits(bitcast<i32>(packed), 10u, 10u),
        extractBits(bitcast<i32>(packed), 20u, 10u));
    return vec3f(signed) / 511.0;
}
