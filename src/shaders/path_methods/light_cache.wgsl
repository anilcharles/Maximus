// Paths remember how bright the places are where they end up, and later ones stop there. Much less
// to follow, but light in corners and behind thin walls is only about right.
//
// As in "SHaRC: Spatially Hashed Radiance Cache" by NVIDIA, and like the light cache of V-Ray.

const KEPT = 4u;
const SHARES = false;

const CELLS = 262144u;
// Its name, how many paths it knows, and the sum of their red, green and blue.
const CELL_WORDS = 5u;
const CELL_SCALE = 0.02;
// Below this, a place isn't known well enough.
const LEAST = 16u;
// How many of the paths go on, so that the light stays up to date.
const TEACHERS = 0.1;

var<private> teaches: bool;

fn prepare(hit: Hit, bounces: u32) {
    if bounces == 0u {
        teaches = random() < TEACHERS;
    }
}

// a: 1 if it is known. `density` is from the most blurred bounce so far.
fn known_light(hit: Hit, bounces: u32, density: f32) -> vec4f {
    let size = cell_size(hit.surface.position);
    // Places can be told apart in sharp reflections and close to an edge.
    if bounces == 0u || teaches && bounces == 1u || density > 2.0
        || sharpest_roughness(hit.surface) < 0.4
        || hit.surface.translucent > 0.0 || hit.surface.scatter > 0.0 || hit.distance < size * 1.5 {
        return vec4f(0.0);
    }
    // From somewhere near, which hides the edges between places.
    let moved = (random2() - 0.5) * size;
    let around = basis(hit.surface.normal);
    let place = hit.surface.position + around[0] * moved.x + around[1] * moved.y;
    let cell = find_cell(place, hit.surface.normal, false);
    if cell == NO_CELL {
        return vec4f(0.0);
    }
    let count = atomicLoad(&memory[cell]);
    if count < LEAST {
        return vec4f(0.0);
    }
    let sum = vec3f(vec3u(atomicLoad(&memory[cell + 1u]), atomicLoad(&memory[cell + 2u]),
        atomicLoad(&memory[cell + 3u])));
    let light = sum / (f32(count) * 1024.0 * frame.zenith.w);
    return vec4f(light * max(hit.surface.color, vec3f(0.02)), 1.0);
}

fn learn(light: vec3f, count: u32) {
    // The camera sees the first one, and needs all of its details.
    for (var i = 1u; i < min(count, KEPT); i++) {
        let step = steps[i];
        if !step.is_rough {
            continue;
        }
        let cell = find_cell(step.position, step.normal, true);
        if cell == NO_CELL {
            continue;
        }
        let from_there = (light - step.light) / max(step.carried, vec3f(1e-6));
        let value = from_there / max(step.color, vec3f(0.02)) * frame.zenith.w;
        let whole = vec3u(clamp(value, vec3f(0.0), vec3f(200.0)) * 1024.0 + random());
        for (var c = 0u; c < 3u; c++) {
            atomicAdd(&memory[cell + 1u + c], whole[c]);
        }
        let known = atomicAdd(&memory[cell], 1u) + 1u;
        if known >= part.most {
            // What was learned long ago counts less and less. Of all paths that notice it at once, only
            // the one that changes the number does this.
            let left = part.most / 2u;
            if atomicCompareExchangeWeak(&memory[cell], known, left).exchanged {
                let lost = 1.0 - f32(left) / f32(known);
                for (var c = 1u; c < 4u; c++) {
                    atomicSub(&memory[cell + c], u32(f32(atomicLoad(&memory[cell + c])) * lost));
                }
            }
        }
    }
}

fn shared_light(hit: Hit, own: Bounce, light: vec3f) -> Shared {
    return Shared();
}

fn share_nothing() {}

fn shares(hit: Hit) -> bool {
    return false;
}
