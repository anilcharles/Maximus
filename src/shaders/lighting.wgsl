//#use clouds
//#use probes
// Lights every pixel of the G-buffer.

@group(0) @binding(1) var color_texture: texture_2d<f32>;
@group(0) @binding(2) var normal_texture: texture_2d<f32>;
@group(0) @binding(3) var depth_texture: texture_depth_2d;
@group(0) @binding(4) var<storage, read> lights: array<Light>;
@group(0) @binding(5) var reflection_table: texture_2d<f32>;
@group(0) @binding(6) var linear_sampler: sampler;
@group(0) @binding(7) var output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(8) var<uniform> views: array<View, VIEWS>;
@group(0) @binding(9) var shadow_map: texture_depth_2d_array;
@group(0) @binding(10) var shadow_sampler: sampler_comparison;
@group(0) @binding(11) var<storage, read> clusters: array<u32>;
@group(0) @binding(12) var occlusion_texture: texture_2d<f32>;
// 13 to 16 are the probes.
@group(0) @binding(17) var lamp_shadow_map: texture_depth_2d_array;
// Light that materials give off, or a single black pixel if none does.
@group(0) @binding(18) var glow_texture: texture_2d<f32>;
// What each pixel mirrors of the picture, and how much of that is known. Or a single empty pixel.
@group(0) @binding(19) var mirrored_texture: texture_2d<f32>;
// The light of all lamps with shadows from many_lights.rs. Or a single pixel, if only shadow maps say it.
@group(0) @binding(22) var lamp_light_texture: texture_2d<f32>;
// How much of the sun arrives, with virtual shadow maps. Or a single pixel.
@group(0) @binding(23) var sun_part_texture: texture_2d<f32>;
// The matte light on surfaces that light gets into, for subsurface.wgsl. Or a single pixel.
@group(0) @binding(26) var matte_output: texture_storage_2d<rgba16float, write>;
// What only some materials have: see `pack_traits`. Or a single pixel, if none does.
@group(0) @binding(27) var traits_texture: texture_2d<u32>;

// That light, as far as it is added up. Only for such surfaces.
var<private> matte: vec3f;

// How much of the sun reaches a point in one part of the shadow map: the average of 16 places
// in an area of 4 x 4 texels.
fn cascade_light(cascade: u32, place: vec3f) -> f32 {
    let texel = 1.0 / vec2f(textureDimensions(shadow_map));
    var light = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let offset = (vec2f(f32(x), f32(y)) - 1.5) * texel;
            light += textureSampleCompareLevel(
                shadow_map, shadow_sampler, place.xy + offset, cascade, place.z);
        }
    }
    return light / 16.0;
}

// How much of the sun reaches a surface, from 0 in full shadow to 1.
fn sun_visibility(position: vec3f, normal: vec3f) -> f32 {
    // Within this distance of the edge, one part of the map fades into the next.
    let edge = 0.06;
    var light = 0.0;
    var weight = 1.0;
    // How far below the real surface a simpler mesh can be here, which the shadow map may show.
    var error = 0.0;
    if uses(USE_LOD) {
        error = views[0].detail.x * distance(position, frame.camera_position.xyz);
    }
    for (var i = 0u; i < CASCADES; i++) {
        let view = &views[i + 1u].view_projection;
        // The size of a texel in the world.
        let row = vec3f((*view)[0].x, (*view)[1].x, (*view)[2].x);
        let texel = 2.0 / (length(row) * f32(textureDimensions(shadow_map).x));
        // Look a little above the surface, or it would cast a shadow on itself.
        let slope = 1.0 - saturate(dot(normal, frame.sun_direction.xyz));
        let start = position + normal * (texel * (1.0 + 2.0 * slope) + error);
        let clip = (*view * vec4f(start, 1.0)).xyz;
        let place = vec3f(clip.xy * vec2f(0.5, -0.5) + 0.5, clip.z);
        let inside = 0.5 - max(abs(place.x - 0.5), abs(place.y - 0.5));
        // Beyond the far end of this part nothing was drawn, but the next one reaches further.
        if inside <= 0.004 || place.z >= 1.0 {
            continue;
        }
        let part = weight * saturate((inside - 0.004) / edge);
        light += part * cascade_light(i, place);
        weight -= part;
        if weight < 0.001 {
            return light;
        }
    }
    return light + weight;
}

// How much of a lamp's light reaches a surface: the average of four places.
fn lamp_visibility(slot: u32, light: Light, position: vec3f, normal: vec3f) -> f32 {
    let from_light = position - light.position;
    let size = abs(from_light);
    let far = max(size.x, max(size.y, size.z));
    // The side of the cube. Must match `DIRECTIONS` in lamp_shadows.rs.
    var side = 0u;
    if far == size.x {
        side = select(1u, 0u, from_light.x > 0.0);
    } else if far == size.y {
        side = select(3u, 2u, from_light.y > 0.0);
    } else {
        side = select(5u, 4u, from_light.z > 0.0);
    }
    // Look a little above the surface, or it would cast a shadow on itself.
    let texel = 2.0 * far / f32(textureDimensions(lamp_shadow_map).x);
    let slope = 1.0 - saturate(dot(normal, -normalize(from_light)));
    let start = position + normal * texel * (1.0 + 2.0 * slope);
    let part = slot * 6u + side;
    let clip = views[FIRST_LAMP_VIEW + part].view_projection * vec4f(start, 1.0);
    let place = clip.xyz / clip.w;
    let uv = place.xy * vec2f(0.5, -0.5) + 0.5;
    let step = 0.75 / f32(textureDimensions(lamp_shadow_map).x);
    var visible = 0.0;
    for (var i = 0u; i < 4u; i++) {
        let offset = vec2f(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
        visible += textureSampleCompareLevel(
            lamp_shadow_map, shadow_sampler, uv + offset * step, part, place.z);
    }
    return visible * 0.25;
}

const CONTACT_STEPS = 12u;

// How much light reaches a surface past the small things next to it, which are finer than a texel of
// a shadow map. Follows the light a little way through what the picture shows. `side` is the way
// that the lit side faces.
fn contact_visibility(position: vec3f, side: vec3f, to_light: vec3f, limit: f32) -> f32 {
    let clip = frame.view_projection * vec4f(position, 1.0);
    let pixel = 2.0 * frame.slopes.y * frame.size.w * clip.w;
    // Only what the shadow maps miss. Further away, they know the shadows of grass and leaves better.
    let reach = min(clamp(6.0 * pixel, 0.2, 0.3), limit);
    let start = position + side * (1.5 * pixel);
    let place = (clip.xy / clip.w * vec2f(0.5, -0.5) + 0.5) * frame.size.xy;
    var turn = 0.0;
    if uses(USE_UPSCALING) {
        turn = f32(frame.number % 16u) * 0.618;
    }
    let shift = fract(52.9829189 * fract(dot(floor(place), vec2f(0.06711056, 0.00583715))) + turn);
    for (var i = 0u; i < CONTACT_STEPS; i++) {
        let part = (f32(i) + 0.2 + 0.8 * shift) / f32(CONTACT_STEPS);
        let there = frame.view_projection * vec4f(start + to_light * (part * reach), 1.0);
        let uv = there.xy / there.w * vec2f(0.5, -0.5) + 0.5;
        if there.w <= frame.slopes.z || any(uv <= vec2f(0.0)) || any(uv >= vec2f(1.0)) {
            break;
        }
        let at = vec2u(uv * frame.size.xy);
        let depth = textureLoad(depth_texture, at, 0);
        let behind = there.w - view_distance(depth);
        // Nobody knows how thick things are, so light passes behind what is much closer.
        if behind > 0.5 * pixel && behind < 0.06 + 2.0 * pixel
            && textureLoad(normal_texture, at, 0).w <= 0.0 {
            return smoothstep(0.7, 1.0, part);
        }
    }
    return 1.0;
}

// The side of a surface that a light shines on. It can shine through from the other side.
fn lit_side(surface: Surface, to_light: vec3f) -> vec3f {
    return select(surface.normal, -surface.normal, dot(surface.normal, to_light) < 0.0);
}

fn knows_lamp_light() -> bool {
    return uses(USE_MANYLIGHTS) && textureDimensions(lamp_light_texture).x >= u32(frame.size.x);
}

fn lamp_light(surface: Surface, index: u32) -> vec3f {
    let light = lights[index];
    let to_light = light.position - surface.position;
    let distance = length(to_light);
    if distance >= light.range {
        return vec3f(0.0);
    }
    var arrives = vec3f(1.0);
    let arriving = light.color * falloff(distance, light.range);
    let sent = sent_on(facing_lamp(surface, light, distance), to_light / distance);
    let color = (sent.matte + sent.glossy) * arriving;
    if uses(USE_LAMPSHADOWS) && !knows_lamp_light() && any(color > vec3f(0.0)) {
        for (var slot = 0u; slot < SHADOWED_LAMPS; slot++) {
            if frame.shadowed_lamps[slot] == index {
                arrives *= lamp_visibility(slot, light, surface.position, surface.normal);
                if uses(USE_CONTACTSHADOWS) {
                    let direction = to_light / distance;
                    arrives *= contact_visibility(
                        surface.position, lit_side(surface, direction), direction, distance);
                }
            }
        }
    }
    if surface.scatter > 0.0 {
        matte += arrives * sent.matte * arriving;
    }
    return color * arrives;
}

fn all_lamps(surface: Surface, uv: vec2f, depth: f32) -> vec3f {
    var lamps = vec3f(0.0);
    if uses(USE_CLUSTERS) {
        let tile = vec2u(uv * vec2f(CLUSTERS.xy));
        let slice = cluster_slice(view_distance(depth));
        let cluster = (slice * CLUSTERS.y + tile.y) * CLUSTERS.x + tile.x;
        let words = cluster_words();
        for (var word = 0u; word < words; word++) {
            var bits = clusters[cluster * words + word];
            while bits != 0u {
                let bit = firstTrailingBit(bits);
                bits &= bits - 1u;
                lamps += lamp_light(surface, word * 32u + bit);
            }
        }
    } else {
        for (var i = 0u; i < frame.light_count; i++) {
            lamps += lamp_light(surface, i);
        }
    }
    return lamps;
}

fn direct_light(surface: Surface, uv: vec2f, depth: f32) -> vec3f {
    var light = vec3f(0.0);
    if uses(USE_SUN) {
        let sent = sent_on(surface, frame.sun_direction.xyz);
        let whole = (sent.matte + sent.glossy) * frame.sun_color.rgb;
        var sun = 1.0;
        if uses(USE_SHADOWS) && any(whole > vec3f(0.0)) {
            let to_sun = lit_side(surface, frame.sun_direction.xyz);
            if uses(USE_VIRTUALSHADOWS) {
                sun *= textureLoad(sun_part_texture, vec2u(uv * frame.size.xy), 0).r;
            } else {
                sun *= sun_visibility(surface.position, to_sun);
            }
            if uses(USE_CONTACTSHADOWS) && sun > 0.0 {
                sun *= contact_visibility(
                    surface.position, to_sun, frame.sun_direction.xyz, 1000.0);
            }
        }
        sun *= cloud_shadow(surface.position);
        light += whole * sun;
        if surface.scatter > 0.0 {
            matte += sent.matte * frame.sun_color.rgb * sun;
        }
    }
    if uses(USE_LIGHTS) {
        let knows = knows_lamp_light();
        let without_lamps = matte;
        var lamps = vec3f(0.0);
        // If it is known, only what light gets into has to know which part of it is matte.
        if !knows || surface.scatter > 0.0 && frame.lens.w == 0.0 {
            lamps = all_lamps(surface, uv, depth);
        }
        if knows {
            let known = textureLoad(lamp_light_texture, vec2u(uv * frame.size.xy), 0).rgb;
            if frame.lens.w == 0.0 {
                matte = without_lamps + (matte - without_lamps) * known / max(lamps, vec3f(1e-7));
            } else if surface.scatter > 0.0 {
                // About as much of it is matte as of light from all around.
                let own = matte_color(surface) / PI;
                matte += known * own / (own + glossy_color(surface));
            }
            lamps = known;
        }
        light += lamps;
    }
    return light;
}

// The light from all around: `diffuse` is all light on the surface, and `reflected` the
// brightness in the direction it mirrors. `varnished` is the same for clear varnish on it.
fn ambient_light(surface: Surface, diffuse: vec3f, reflected: vec3f, varnished: vec3f) -> vec3f {
    if HAS_HAIR && surface.hair {
        let sent = hair_around(surface);
        return (sent.matte + sent.glossy) * diffuse / PI;
    }
    let n_v = saturate(dot(surface.normal, surface.view));
    let table = textureSampleLevel(
        reflection_table, linear_sampler, vec2f(n_v, surface.roughness), 0.0).xy;
    var specular = reflectance(surface) * table.x + grazing_reflectance(surface) * table.y;
    var own = (1.0 - specular) * (1.0 - surface.metallic) * surface.color / PI;
    var varnish = vec3f(0.0);
    if surface.special {
        if surface.fuzz > 0.0 {
            let sum = fuzz_sum(surface.roughness, n_v);
            let most = max(surface.tint.r, max(surface.tint.g, surface.tint.b));
            own *= 1.0 - surface.fuzz * most * sum;
            specular = mix(specular, surface.tint * sum, surface.fuzz);
        }
        if surface.coat > 0.0 {
            let coat = textureSampleLevel(reflection_table, linear_sampler,
                vec2f(n_v, surface.coat_roughness), 0.0).xy;
            varnish = varnished * surface.coat * (0.04 * coat.x + coat.y);
            let left = 1.0 - coat_fresnel(surface, n_v);
            own *= left;
            specular *= left;
        }
    }
    if surface.scatter > 0.0 {
        matte += own * diffuse * (1.0 - surface.occluded);
    }
    return own * diffuse + specular * reflected + varnish;
}

// Light also bounces between the surfaces that block each other, more so if they are bright.
// Fitted to path-traced results by Jimenez et al. (2016), as in gtao.wgsl.
fn with_bounces(visible: f32, color: vec3f) -> vec3f {
    let a = 2.0404 * color - 0.3324;
    let b = -4.7951 * color + 0.6417;
    let c = 2.7552 * color + 0.6903;
    return max(vec3f(visible), ((visible * a + b) * visible + c) * visible);
}

// From "Moving Frostbite to Physically Based Rendering" (Lagarde and de Rousiers, 2014).
fn reflection_visibility(visible: f32, n_v: f32, roughness: f32) -> f32 {
    return saturate(pow(n_v + visible, exp2(-16.0 * roughness - 1.0)) - 1.0 + visible);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let pixel = id.xy;
    if any(pixel >= vec2u(frame.size.xy)) {
        return;
    }
    if uses(USE_SUBSURFACE) {
        textureStore(matte_output, pixel, vec4f(0.0));
    }
    let depth = textureLoad(depth_texture, pixel, 0);
    let uv = (vec2f(pixel) + 0.5) * frame.size.zw;
    // Any depth will do to find the direction of the sky.
    let position = world_position(uv, max(depth, 1e-4));
    let to_camera = frame.camera_position.xyz - position;
    let distance = length(to_camera);
    let view = to_camera / distance;
    if depth == 0.0 {
        // Previews show only the thing itself.
        if frame.jitter.w > 0.0 {
            textureStore(output, pixel, vec4f(0.0));
            return;
        }
        textureStore(output, pixel, vec4f(background(-view), 1.0));
        return;
    }

    let color = textureLoad(color_texture, pixel, 0);
    let normal = textureLoad(normal_texture, pixel, 0);
    var light = color.rgb * normal.w;
    if normal.w <= 0.0 {
        var surface: Surface;
        surface.position = position;
        surface.normal = decode_direction(normal.xy);
        surface.view = view;
        surface.color = color.rgb;
        surface.roughness = normal.z;
        surface.metallic = color.a;
        let leaf = unpack_leaf(normal.w);
        surface.translucent = leaf.x;
        surface.dull = leaf.y;
        surface.scatter = leaf.z;
        if all(pixel < textureDimensions(traits_texture)) {
            surface = unpack_traits(textureLoad(traits_texture, pixel, 0).rg, surface);
        }
        light = direct_light(surface, uv, depth);
        let probes = uses(USE_GI) && frame.probe_levels[0].w > 0.0;
        var seen = vec4f(0.0);
        if uses(USE_REFLECTIONS) && all(pixel < textureDimensions(mirrored_texture)) {
            seen = textureLoad(mirrored_texture, pixel, 0);
        }
        if uses(USE_SKY) || probes || seen.a > 0.0 {
            let blur = surface.roughness * surface.roughness;
            // Hair gets light from every side that the camera can see of a strand.
            var facing = surface.normal;
            if HAS_HAIR && surface.hair {
                facing = normalize(view - surface.along * dot(surface.along, view) + surface.normal * 0.5);
            }
            var mirrored = reflect(-view, surface.normal);
            if surface.stretch != 0.0 {
                // What is mirrored is longer across the lines: from "Moving Frostbite to Physically Based
                // Rendering" (Lagarde and de Rousiers, 2014).
                let axes = brushed_basis(surface);
                let line = select(axes[0], axes[1], surface.stretch > 0.0);
                let bent = normalize(cross(cross(line, view), line));
                let turned = normalize(mix(surface.normal, bent,
                    abs(surface.stretch) * saturate(5.0 * surface.roughness)));
                mirrored = reflect(-view, turned);
            }
            var varnished = vec3f(0.0);
            // What is not the color of the surface already.
            let through = select(vec3f(1.0), surface.tint, surface.special);
            var diffuse = vec3f(0.0);
            var reflected = vec3f(0.0);
            if uses(USE_SKY) {
                var front = sky_irradiance(facing);
                if has_clouds() && uses(USE_SUN) {
                    // Clouds send on some of the sunlight they take, in all directions.
                    let taken = 1.0 - cloud_shadow(position);
                    front += frame.sun_color.rgb * max(frame.sun_direction.y, 0.0)
                        * (taken * 0.25 * (0.5 + 0.5 * surface.normal.y));
                }
                diffuse = front;
                if surface.translucent > 0.0 {
                    diffuse = mix(front, sky_irradiance(-surface.normal) * through, surface.translucent);
                }
                reflected = mix(sky_reflection(mirrored, surface.roughness), front / PI, blur);
                if surface.coat > 0.0 {
                    let rough = surface.coat_roughness;
                    varnished = mix(sky_reflection(mirrored, rough), front / PI, rough * rough);
                }
            }
            var around = ProbeLight();
            if probes {
                around = probe_light_at(position, facing, view, mirrored);
            }
            if around.ready {
                diffuse = around.diffuse;
                if surface.translucent > 0.0 {
                    let back = probe_light_at(position, -surface.normal, view, mirrored);
                    if back.ready {
                        diffuse = mix(diffuse, back.diffuse * through, surface.translucent);
                    }
                }
                // Probes know no details. So where the sky is open, show it instead.
                let open = dot(around.mirrored, vec3f(1.0))
                    / max(dot(sky_irradiance(mirrored), vec3f(1.0)), 1e-4);
                let clear = select(0.0, saturate(2.0 * open - 1.0), uses(USE_SKY));
                let sharp = mix(
                    around.mirrored / PI, sky_reflection(mirrored, surface.roughness), clear);
                reflected = mix(sharp, around.mirrored / PI, blur);
                if surface.coat > 0.0 {
                    let rough = surface.coat_roughness;
                    let sharp = mix(around.mirrored / PI, sky_reflection(mirrored, rough), clear);
                    varnished = mix(sharp, around.mirrored / PI, rough * rough);
                }
            }
            if uses(USE_GTAO) {
                let visible = textureLoad(occlusion_texture, pixel, 0).r;
                diffuse *= with_bounces(visible, surface.color);
                reflected *= reflection_visibility(
                    visible, saturate(dot(surface.normal, view)), surface.roughness);
                varnished *= visible;
            }
            // What is in the picture is better known than what the sky and the probes say.
            if surface.coat > 0.0 {
                // The varnish is what mirrors it.
                varnished = mix(varnished, seen.rgb, seen.a);
            } else {
                reflected = mix(reflected, seen.rgb, seen.a);
            }
            light += ambient_light(surface, diffuse, reflected, varnished) * (1.0 - surface.occluded);
        }
        if uses(USE_SUBSURFACE) && surface.scatter > 0.0 {
            matte = matte / max(surface.color, vec3f(1e-3));
            textureStore(matte_output, pixel, vec4f(matte, surface.scatter));
        }
        if all(pixel < textureDimensions(glow_texture)) {
            light += textureLoad(glow_texture, pixel, 0).rgb;
        }
    }
    if !uses(USE_VOLUMETRICS) {
        // Otherwise air.wgsl adds it.
        light = fog(light, -view, distance);
    }
    textureStore(output, pixel, vec4f(light, 1.0));
}
