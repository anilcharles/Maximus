// Reads the sun's cascaded shadow for a point in the air. For shaders that say
// `//#use sun_reaches` and have `views`, `shadow_map` and `shadow_sampler`.

// How much of the sun reaches a place. `bias` is how much closer to the sun it is looked up, as a part of
// the depth of the map, so that surfaces cast no shadow on themselves.
fn sun_reaches(position: vec3f, bias: f32) -> f32 {
    if !uses(USE_SHADOWS) {
        return 1.0;
    }
    for (var i = 0u; i < CASCADES; i++) {
        let clip = (views[i + 1u].view_projection * vec4f(position, 1.0)).xyz;
        let place = clip.xy * vec2f(0.5, -0.5) + 0.5;
        if all(place > vec2f(0.004)) && all(place < vec2f(0.996)) && clip.z < 1.0 {
            return textureSampleCompareLevel(shadow_map, shadow_sampler, place, i, clip.z + bias);
        }
    }
    return 1.0;
}

