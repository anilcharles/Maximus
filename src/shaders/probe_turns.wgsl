// Which probes are lit in a frame: all of them in turn. Comes after probe_trace.wgsl or
// probe_update.wgsl. probe_choice.wgsl is the other way.

const NO_PROBE = 0xffffffffu;

fn probe_in_turn(turn: u32) -> u32 {
    if turn >= frame.probe_turn.y {
        return NO_PROBE;
    }
    return (frame.probe_turn.x + turn) * 2477u % PROBES;
}

// How many earlier times still count for a probe.
fn most_times(probe: u32) -> i32 {
    return i32(frame.probe_turn.z);
}
