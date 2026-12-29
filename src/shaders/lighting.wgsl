// Lights every pixel of the G-buffer.

@group(0) @binding(1) var color_texture: texture_2d<f32>;
@group(0) @binding(2) var normal_texture: texture_2d<f32>;
@group(0) @binding(3) var depth_texture: texture_depth_2d;
@group(0) @binding(4) var<storage, read> lights: array<Light>;
@group(0) @binding(5) var reflection_table: texture_2d<f32>;
@group(0) @binding(6) var linear_sampler: sampler;
@group(0) @binding(7) var output: texture_storage_2d<rgba16float, write>;

fn direct_light(surface: Surface) -> vec3f {
    var light = vec3f(0.0);
    if uses(USE_SUN) {
        light += brdf(surface, frame.sun_direction.xyz) * frame.sun_color.rgb;
    }
    if uses(USE_LIGHTS) {
        for (var i = 0u; i < frame.light_count; i++) {
            let to_light = lights[i].position - surface.position;
            let distance = length(to_light);
            if distance < lights[i].range {
                light += brdf(surface, to_light / distance)
                    * lights[i].color * falloff(distance, lights[i].range);
            }
        }
    }
    return light;
}

// The light from all around: `diffuse` is all light on the surface, and `reflected` the
// brightness in the direction it mirrors.
fn ambient_light(surface: Surface, diffuse: vec3f, reflected: vec3f) -> vec3f {
    let n_v = saturate(dot(surface.normal, surface.view));
    let table = textureSampleLevel(
        reflection_table, linear_sampler, vec2f(n_v, surface.roughness), 0.0).xy;
    let specular = reflectance(surface) * table.x + table.y;
    let matte = (1.0 - specular) * (1.0 - surface.metallic) * surface.color / PI;
    return matte * diffuse + specular * reflected;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let pixel = id.xy;
    if any(pixel >= vec2u(frame.size.xy)) {
        return;
    }
    let depth = textureLoad(depth_texture, pixel, 0);
    let uv = (vec2f(pixel) + 0.5) * frame.size.zw;
    // Any depth will do to find the direction of the sky.
    let position = world_position(uv, max(depth, 1e-4));
    let to_camera = frame.camera_position.xyz - position;
    let distance = length(to_camera);
    let view = to_camera / distance;
    if depth == 0.0 {
        textureStore(output, pixel, vec4f(sky(-view), 1.0));
        return;
    }

    let color = textureLoad(color_texture, pixel, 0);
    let normal = textureLoad(normal_texture, pixel, 0);
    var light = color.rgb * normal.w;
    if normal.w == 0.0 {
        var surface: Surface;
        surface.position = position;
        surface.normal = decode_direction(normal.xy);
        surface.view = view;
        surface.color = color.rgb;
        surface.roughness = normal.z;
        surface.metallic = color.a;
        light = direct_light(surface);
        if uses(USE_SKY) {
            let diffuse = sky_irradiance(surface.normal);
            let mirrored = sky(reflect(-view, surface.normal));
            let reflected = mix(mirrored, diffuse / PI, surface.roughness * surface.roughness);
            light += ambient_light(surface, diffuse, reflected);
        }
    }
    textureStore(output, pixel, vec4f(fog(light, -view, distance), 1.0));
}
