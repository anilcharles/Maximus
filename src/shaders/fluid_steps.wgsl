//#use fluid
// Moves the air, heat and smoke of a grid on by one step: it carries them along, lifts what is hot, lets it
// whirl, and finds the pressure that keeps air from piling up. After "Stable Fluids" (Stam, 1999), with
// "Visual Simulation of Smoke" (Fedkiw et al., 2001) for the whirls and "An Unconditionally Stable
// MacCormack Method" (Selle et al., 2008) for what keeps smoke sharp.

// xyz: meters a second
@group(0) @binding(31) var velocity: texture_3d<f32>;
// x: smoke, y: heat, both 1 where they come from
@group(0) @binding(32) var matter: texture_3d<f32>;
// x: pressure, y: what flows out of the cell, z: 1 if something solid is there
@group(0) @binding(33) var pressure: texture_3d<f32>;
@group(0) @binding(34) var solid: texture_3d<f32>;
// xyz: the axis of the whirl, w: how fast
@group(0) @binding(35) var whirls: texture_3d<f32>;
@group(0) @binding(36) var result: texture_storage_3d<rgba16float, write>;
@group(0) @binding(10) var particle_noise: texture_3d<f32>;
@group(0) @binding(11) var particle_sampler: sampler;
@group(0) @binding(16) var linear_sampler: sampler;

fn is_solid(cell: vec3i) -> bool {
    return fluid.has_solid > 0.0 && !is_outside(cell) && textureLoad(solid, cell, 0).x > 0.5;
}

fn flow(cell: vec3i) -> vec3f {
    if is_outside(cell) {
        return textureLoad(velocity, clamp(cell, vec3i(0), vec3i(fluid.cells) - 1), 0).xyz;
    }
    return textureLoad(velocity, cell, 0).xyz;
}

@compute @workgroup_size(4, 4, 4)
fn find_whirls(@builtin(global_invocation_id) id: vec3u) {
    let at = vec3i(id);
    let x = flow(at + vec3i(1, 0, 0)) - flow(at - vec3i(1, 0, 0));
    let y = flow(at + vec3i(0, 1, 0)) - flow(at - vec3i(0, 1, 0));
    let z = flow(at + vec3i(0, 0, 1)) - flow(at - vec3i(0, 0, 1));
    let whirl = vec3f(y.z - z.y, z.x - x.z, x.y - y.x) * 0.5 / fluid.cell;
    textureStore(result, id, vec4f(whirl, length(whirl)));
}

fn whirl_speed(cell: vec3i) -> f32 {
    return textureLoad(whirls, clamp(cell, vec3i(0), vec3i(fluid.cells) - 1), 0).w;
}

// Where what is in a place now was a step ago, in cells of the grid that `velocity` has
fn origin_of(old: vec3f) -> vec3f {
    let middle = textureSampleLevel(velocity, linear_sampler, old / fluid.cells, 0.0).xyz;
    // Halfway back, air went elsewhere already.
    let half = old - middle * fluid.step * 0.5 / fluid.cell;
    let speed = textureSampleLevel(velocity, linear_sampler, half / fluid.cells, 0.0).xyz;
    return old - speed * fluid.step / fluid.cell;
}

fn is_far(place: vec3f) -> bool {
    return any(place < vec3f(0.0)) || any(place > fluid.cells);
}

@compute @workgroup_size(4, 4, 4)
fn move_air(@builtin(global_invocation_id) id: vec3u) {
    let at = vec3i(id);
    if is_solid(at) {
        textureStore(result, id, vec4f(0.0));
        return;
    }
    let origin = origin_of(vec3f(id) + 0.5 + fluid.shift);
    var speed = fluid.wind;
    var there = vec2f(0.0);
    if !is_far(origin) {
        speed = textureSampleLevel(velocity, linear_sampler, origin / fluid.cells, 0.0).xyz;
        there = textureSampleLevel(matter, linear_sampler, origin / fluid.cells, 0.0).xy;
    }
    speed.y += (fluid.lift * there.y - fluid.weight * there.x) * fluid.step;
    // Whirls that the grid is too coarse for would die down.
    let from_cell = vec3i(floor(origin));
    let rise = vec3f(
        whirl_speed(from_cell + vec3i(1, 0, 0)) - whirl_speed(from_cell - vec3i(1, 0, 0)),
        whirl_speed(from_cell + vec3i(0, 1, 0)) - whirl_speed(from_cell - vec3i(0, 1, 0)),
        whirl_speed(from_cell + vec3i(0, 0, 1)) - whirl_speed(from_cell - vec3i(0, 0, 1)));
    let whirl = textureLoad(whirls, clamp(from_cell, vec3i(0), vec3i(fluid.cells) - 1), 0).xyz;
    let toward = rise / max(length(rise), 1e-5);
    speed += cross(toward, whirl) * fluid.cell * 3.0 * fluid.step;
    // Chance, so that no two flames are alike.
    let place = (fluid.corner + (vec3f(id) + 0.5) * fluid.cell) / fluid.reach;
    let chance = textureSampleLevel(particle_noise, particle_sampler,
        place * 0.9 + vec3f(fluid.seed, fluid.seed * 3.0 - fluid.time * 0.45, fluid.time * 0.13), 0.0).gba;
    speed += (chance - 0.5) * fluid.swirl * fluid.lift * saturate(there.x + there.y) * fluid.step;
    // The wind takes it along, and quickly so where there is nothing else.
    let calm = mix(1.5, fluid.drag, saturate(there.x + there.y * 2.0));
    speed += (fluid.wind - speed) * (1.0 - exp(-calm * fluid.step));
    let fastest = 0.9 * 8.0 * fluid.cell / fluid.step;
    speed *= min(1.0, fastest / max(length(speed), 1e-5));
    textureStore(result, id, vec4f(speed, 0.0));
}

// If a place, in meters from the corner, is in the box that gives it off
fn in_source(place: vec3f) -> f32 {
    let away = (place - fluid.source) / fluid.source_half;
    // Round from above, or it would look like a burning box.
    let round = (1.0 - length(away.xz)) * min(fluid.source_half.x, fluid.source_half.z);
    let high = (1.0 - abs(away.y)) * fluid.source_half.y;
    // Less at the edge, and never thinner than a cell.
    return saturate(0.5 + round / (fluid.cell + 0.35 * fluid.source_half.x)) * saturate(0.5 + high / fluid.cell);
}

@compute @workgroup_size(4, 4, 4)
fn find_outflow(@builtin(global_invocation_id) id: vec3u) {
    let at = vec3i(id);
    var out = 0.0;
    out += flow(at + vec3i(1, 0, 0)).x - flow(at - vec3i(1, 0, 0)).x;
    out += flow(at + vec3i(0, 1, 0)).y - flow(at - vec3i(0, 1, 0)).y;
    out += flow(at + vec3i(0, 0, 1)).z - flow(at - vec3i(0, 0, 1)).z;
    out -= 2.0 * fluid.spread * in_source((vec3f(id) + 0.5) * fluid.cell);
    // The pressure of the step before is a good start.
    let old = at + vec3i(round(fluid.shift));
    var before = 0.0;
    if !is_outside(old) {
        before = textureLoad(pressure, old, 0).x;
    }
    textureStore(result, id, vec4f(before, out * 0.5, f32(is_solid(at)), 0.0));
}

// Air goes out freely at the edge of the grid, and not at all where something solid is.
fn press(cell: vec3i, own: f32) -> f32 {
    if is_outside(cell) {
        return 0.0;
    }
    let there = textureLoad(pressure, cell, 0);
    return select(there.x, own, there.z > 0.5);
}

@compute @workgroup_size(4, 4, 4)
fn even_out(@builtin(global_invocation_id) id: vec3u) {
    let at = vec3i(id);
    let here = textureLoad(pressure, at, 0);
    var sum = press(at + vec3i(1, 0, 0), here.x) + press(at - vec3i(1, 0, 0), here.x);
    sum += press(at + vec3i(0, 1, 0), here.x) + press(at - vec3i(0, 1, 0), here.x);
    sum += press(at + vec3i(0, 0, 1), here.x) + press(at - vec3i(0, 0, 1), here.x);
    textureStore(result, id, vec4f((sum - here.y) / 6.0, here.yz, 0.0));
}

@compute @workgroup_size(4, 4, 4)
fn push_apart(@builtin(global_invocation_id) id: vec3u) {
    let at = vec3i(id);
    let here = textureLoad(pressure, at, 0);
    if here.z > 0.5 {
        textureStore(result, id, vec4f(0.0));
        return;
    }
    let slope = vec3f(
        press(at + vec3i(1, 0, 0), here.x) - press(at - vec3i(1, 0, 0), here.x),
        press(at + vec3i(0, 1, 0), here.x) - press(at - vec3i(0, 1, 0), here.x),
        press(at + vec3i(0, 0, 1), here.x) - press(at - vec3i(0, 0, 1), here.x));
    textureStore(result, id, vec4f(flow(at) - slope * 0.5, 0.0));
}

fn matter_at(place: vec3f) -> vec2f {
    return textureSampleLevel(matter, linear_sampler, place / fluid.cells, 0.0).xy;
}

@compute @workgroup_size(4, 4, 4)
fn move_matter(@builtin(global_invocation_id) id: vec3u) {
    let cell = vec3i(id);
    if is_solid(cell) {
        textureStore(result, id, vec4f(0.0));
        return;
    }
    let at = vec3f(id) + 0.5;
    // The air is known in the new grid already, and what it carries in the old one.
    let here = origin_of(at);
    let origin = here + fluid.shift;
    var now = vec2f(0.0);
    if !is_far(origin) {
        now = matter_at(origin);
        // Going back to where it came from and forth again shows how much got blurred.
        let speed = textureSampleLevel(velocity, linear_sampler, here / fluid.cells, 0.0).xyz;
        let again = matter_at(origin + speed * fluid.step / fluid.cell);
        let sharper = now + (matter_at(at + fluid.shift) - again) * 0.5;
        // But never more than what was around there.
        let low = floor(origin - 0.5) + 0.5;
        var least = vec2f(1e9);
        var most = vec2f(-1e9);
        for (var corner = 0u; corner < 8u; corner++) {
            let side = vec3f(f32(corner & 1u), f32(corner >> 1u & 1u), f32(corner >> 2u));
            let last = vec3i(fluid.cells) - 1;
            let there = textureLoad(matter, clamp(vec3i(low + side), vec3i(0), last), 0).xy;
            least = min(least, there);
            most = max(most, there);
        }
        now = clamp(sharper, least, most);
    }
    let lost = min(now.y, fluid.cooling * fluid.step * (0.5 + 0.5 * now.y));
    now.y -= lost;
    // What burnt is soot.
    now.x += lost * fluid.is_fire * 0.6;
    now.x *= exp(-fluid.fading * fluid.step);
    if fluid.strength > 0.0 {
        let place = at * fluid.cell;
        let inside = in_source(place);
        // It comes in tongues that move about.
        let world = (fluid.corner + place) / max(fluid.source_half.x + fluid.source_half.z, 0.05);
        let chance = textureSampleLevel(particle_noise, particle_sampler,
            world * 0.7 + vec3f(fluid.seed * 5.0, -fluid.time * 0.5, fluid.time * 0.37), 0.0).r;
        let given = inside * smoothstep(0.35, 0.6, chance + 0.15 * fluid.strength + 0.15 * (1.0 - fluid.is_fire)) * min(fluid.strength, 1.5);
        now.y = max(now.y, given);
        now.x = max(now.x, given * (1.0 - fluid.is_fire) * 0.9);
    }
    textureStore(result, id, vec4f(now, 0.0, 0.0));
}
