// Path tracing as Cycles does it: every path finds its own way. See path_methods.rs.

const KEPT = 0u;
const SHARES = false;

fn prepare(hit: Hit, bounces: u32) {}

fn known_light(hit: Hit, bounces: u32, density: f32) -> vec4f {
    return vec4f(0.0);
}

fn learn(light: vec3f, count: u32) {}

fn shared_light(hit: Hit, own: Bounce, light: vec3f) -> Shared {
    return Shared();
}

fn share_nothing() {}

fn shares(hit: Hit) -> bool {
    return false;
}
