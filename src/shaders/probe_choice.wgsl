// Which probes are lit in a frame: those that probe_plan.wgsl chose. Comes after probe_trace.wgsl or
// probe_update.wgsl. probe_turns.wgsl is the other way.

const NO_PROBE = 0xffffffffu;
// Places in `plan`. Must match probe_plan.wgsl.
const TEXELS = 36u;
const RATE = PROBES * TEXELS;
const LIST = RATE + 2u * PROBES;

@group(0) @binding(29) var<storage, read> plan: array<f32>;

fn probe_in_turn(turn: u32) -> u32 {
    if turn >= frame.probe_turn.y || plan[LIST + turn] < 0.0 {
        return NO_PROBE;
    }
    return u32(plan[LIST + turn]);
}

// How many earlier times still count for a probe: as many frames for every probe, however often it is
// lit. One that is rarely lit would only be noise without some more.
fn most_times(probe: u32) -> i32 {
    let least = f32(frame.probe_turn.w);
    return i32(clamp(f32(frame.probe_turn.z) * plan[RATE + probe], least, 250.0));
}
