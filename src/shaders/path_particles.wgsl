// Smoke, fire, rain and the like for path_trace.wgsl, which is put together with this if there are any.
// See path_particles.rs.

const HAS_PARTICLES = true;

// What a ray meets on its way to what is `far` away.
struct Met {
    // It stops at a particle.
    found: bool,
    distance: f32,
    color: vec3f,
    // Light of fire and sparks before that
    glow: vec3f,
}

// As often as a particle hides what is behind it, the ray stops there. So nothing has to be put in order.
// With `is_seen`, the light of fire and sparks counts. Elsewhere, their lamps count for it. What the camera
// goes through fades away.
fn meet(origin: vec3f, direction: vec3f, far: f32, is_seen: bool, from_camera: bool) -> Met {
    var met = Met(false, far, vec3f(0.0), vec3f(0.0));
    var glows = false;
    // Only what is before the place where it stops shines on it, so that has to be known first.
    for (var turn = 0u; turn < 2u; turn++) {
        var query: ray_query;
        rayQueryInitialize(&query, particle_world,
            RayDesc(RAY_FLAG_CULL_BACK_FACING, 0xffu, 0.0, far, origin, direction));
        while rayQueryProceed(&query) {
            let found = rayQueryGetCandidateIntersection(&query);
            let item = particles[found.primitive_index / 8u];
            let one = passed(item, origin, direction, far);
            var look = one.look;
            if from_camera && !is_line(one.kind) {
                look.alpha *= saturate((one.distance - NEAR_PUFF) / item.radius);
                look.glow *= saturate((one.distance - NEAR_PUFF) / item.radius);
            }
            let bright = max(look.glow.r, max(look.glow.g, look.glow.b));
            if turn == 1u {
                if one.distance <= met.distance {
                    met.glow += look.glow;
                }
                continue;
            }
            glows = glows || bright > 0.0;
            if look.alpha > 0.0 && one.distance < met.distance && random() < look.alpha {
                met.found = true;
                met.distance = one.distance;
                // Fire sends on next to nothing of the light that it gets.
                met.color = select(item.around, vec3f(0.0), one.kind == FIRE);
            }
        }
        if !is_seen || !glows {
            break;
        }
    }
    return met;
}

// How much light gets through the particles on a way.
fn particles_between(origin: vec3f, direction: vec3f, distance: f32) -> f32 {
    var kept = 1.0;
    var query: ray_query;
    rayQueryInitialize(&query, particle_world,
        RayDesc(RAY_FLAG_CULL_BACK_FACING, 0xffu, 0.0, distance, origin, direction));
    while rayQueryProceed(&query) {
        let item = particles[rayQueryGetCandidateIntersection(&query).primitive_index / 8u];
        // The lamp of a fire is inside of it.
        if (item.kind & 0xffu) != FIRE {
            kept *= 1.0 - passed(item, origin, direction, distance).look.alpha;
        }
    }
    return kept;
}

// A particle as a surface that sends light to all sides alike: it faces anywhere, and half of the light
// goes through it. Light bounces around inside of it, which makes it brighter.
fn particle_hit(met: Met, origin: vec3f, direction: vec3f) -> Hit {
    var hit: Hit;
    let pick = random2();
    let z = 2.0 * pick.x - 1.0;
    let turn = pick.y * 2.0 * PI;
    let any_way = vec3f(sqrt(max(1.0 - z * z, 0.0)) * vec2f(cos(turn), sin(turn)), z);
    hit.flat_normal = any_way * select(1.0, -1.0, dot(any_way, direction) > 0.0);
    hit.round_normal = hit.flat_normal;
    hit.distance = met.distance;
    hit.surface.position = origin + direction * met.distance;
    hit.surface.normal = hit.flat_normal;
    hit.surface.view = -direction;
    hit.surface.color = met.color * 2.0 / (1.0 + met.color);
    hit.surface.roughness = 1.0;
    hit.surface.dull = 1.0;
    hit.surface.translucent = 0.5;
    return hit;
}
