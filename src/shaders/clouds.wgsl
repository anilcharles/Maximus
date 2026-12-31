// The density of the clouds. The shape comes from noise that repeats, made once by cloud_noise.wgsl.
// After "The Real-time Volumetric Cloudscapes of Horizon: Zero Dawn" (Schneider, 2015).

@group(0) @binding(24) var cloud_noise: texture_3d<f32>;
@group(0) @binding(25) var cloud_sampler: sampler;

const CLOUD_THICKNESS = 700.0;
// How much of the light a meter of the thickest cloud takes.
const CLOUD_EXTINCTION = 0.035;

fn has_clouds() -> bool {
    return uses(USE_VOLUMETRICS) && frame.air.y > 0.0;
}

fn cloud_density(position: vec3f, detailed: bool) -> f32 {
    let height = (position.y - frame.air.z) / CLOUD_THICKNESS;
    if height <= 0.0 || height >= 1.0 {
        return 0.0;
    }
    let drift = vec3f(frame.wind.x, 0.0, frame.wind.y) * frame.jitter.z * 4.0;
    let place = position - drift;
    let shape = textureSampleLevel(cloud_noise, cloud_sampler, place / 5200.0, 0.0);
    // Flat below, and round above.
    let profile = saturate(height * 8.0) * saturate((1.0 - height) * 1.6);
    let cover = mix(0.12, 0.72, frame.air.y);
    let low = shape.r * 0.72 + shape.g * 0.28;
    var density = saturate((low * profile - (1.0 - cover)) / max(cover * 0.6, 0.05));
    if density > 0.0 && detailed {
        let fine = textureSampleLevel(cloud_noise, cloud_sampler, place / 900.0, 0.0);
        let worn = fine.g * 0.5 + fine.b * 0.3 + fine.a * 0.2;
        density = saturate(density - (1.0 - worn) * 0.35 * (1.0 - density));
    }
    return density;
}

// How much of the sun gets through the clouds to a place below them.
fn cloud_shadow(position: vec3f) -> f32 {
    let sun = frame.sun_direction.xyz;
    if !has_clouds() || sun.y < 0.05 || position.y > frame.air.z {
        return 1.0;
    }
    let start = position + sun * ((frame.air.z - position.y) / sun.y);
    let step = CLOUD_THICKNESS / sun.y / 5.0;
    var depth = 0.0;
    for (var i = 0; i < 5; i++) {
        depth += cloud_density(start + sun * (step * (f32(i) + 0.5)), false) * step;
    }
    // Light that is scattered in a cloud mostly goes on downwards.
    return exp(-depth * CLOUD_EXTINCTION * 0.35);
}
