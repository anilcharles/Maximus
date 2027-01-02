// What path_trace.wgsl is put together with instead of path_particles.wgsl if a scene has no particles.

const HAS_PARTICLES = false;

struct Met {
    found: bool,
    distance: f32,
    glow: vec3f,
}

fn meet(origin: vec3f, direction: vec3f, far: f32, is_seen: bool, from_camera: bool) -> Met {
    return Met();
}

fn particles_between(origin: vec3f, direction: vec3f, distance: f32) -> f32 {
    return 1.0;
}

fn particle_hit(met: Met, origin: vec3f, direction: vec3f) -> Hit {
    return Hit();
}
