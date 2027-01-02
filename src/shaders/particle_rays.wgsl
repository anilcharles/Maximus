// What a ray meets of particles. For shaders that say `//#use particle_rays` and `//#use particle_look`. See
// `Traced` in particles.rs.

@group(0) @binding(11) var<storage, read> particles: array<Item>;
@group(0) @binding(12) var particle_noise: texture_3d<f32>;
@group(0) @binding(13) var particle_sampler: sampler;
@group(0) @binding(14) var particle_world: acceleration_structure;

// Fades away this close to the camera, in meters.
const NEAR_PUFF = 0.1;

// Every ray leaves what is around a particle once, also if it starts in there. That can be behind what the
// ray ends at, so such a ray has to go on, and `passed` looks where the particle itself is.
const EACH_ONCE = RAY_FLAG_CULL_FRONT_FACING;

struct Passed {
    look: Look,
    // Where the ray is nearest to its middle.
    distance: f32,
    kind: u32,
}

// What a ray meets of a particle. Nothing if it goes past it, or meets it only behind `far`.
fn passed(item: Item, origin: vec3f, direction: vec3f, far: f32) -> Passed {
    var out: Passed;
    out.kind = item.kind & 0xffu;
    let toward = item.position - origin;
    if is_line(out.kind) {
        // The point of the line that is nearest to the ray
        let line = item.tail - item.position;
        let along = dot(line, direction);
        let size = dot(line, line) - along * along;
        let part = saturate((along * dot(toward, direction) - dot(toward, line)) / max(size, 1e-12));
        let point = toward + line * part;
        out.distance = dot(point, direction);
        let aside = (point - direction * out.distance) / item.radius;
        let shape = max(1.0 - dot(aside, aside), 0.0) * item.alpha;
        if out.distance <= 0.0 || out.distance >= far {
            return out;
        }
        if out.kind == SPARKS {
            let spark = spark_shape(item, length(aside), 1.0 - 2.0 * part) * item.alpha;
            out.look.glow = spark_glow(item, item.around) * spark;
        } else {
            out.look.alpha = shape * 0.6;
        }
        return out;
    }
    out.distance = dot(toward, direction);
    let offset = (direction * out.distance - toward) / item.radius;
    if out.distance <= 0.0 || out.distance >= far || dot(offset, offset) >= 1.0 {
        return out;
    }
    var seen = item;
    if out.kind == SMOKE || out.kind == FIRE {
        // Where it meets something, there is no hard edge.
        seen.alpha *= saturate((far - out.distance) / (item.radius * 0.7) + 0.1);
    }
    var around = offset;
    if out.kind == SPLASH {
        // Seen from the side, as the engine draws it
        let right = normalize(vec3f(direction.z, 0.0, -direction.x) + vec3f(1e-6, 0.0, 0.0));
        around = vec3f(dot(offset, right), offset.y * 2.5, 0.0);
    }
    out.look = look_at_puff(seen, item.around, around);
    return out;
}
