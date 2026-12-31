// What the picture asks of a probe, the probe asks of those around the places that its rays hit. Comes
// after probe_trace.wgsl, probe_choice.wgsl and probe_asking.wgsl.

fn pass_demand_on(probe: u32, direction: vec3f, surface: Surface) {
    var asked = 0.0;
    for (var i = 0u; i < TEXELS; i++) {
        let place = (vec2f(vec2u(i % INNER, i / INNER)) + 0.5) / f32(INNER);
        let side = decode_direction(place * 2.0 - 1.0);
        asked += plan[probe * TEXELS + i] * max(dot(side, direction), 0.0);
    }
    let albedo = dot(surface.color, vec3f(0.2126, 0.7152, 0.0722));
    // A probe that is rarely lit speaks for all the frames in between.
    let amount = asked * albedo * albedo * 4.0 / f32(RAYS) / max(plan[RATE + probe], 0.001);
    ask_probes(surface.position, surface.normal, -direction, surface.normal, amount, 0.0);
}
