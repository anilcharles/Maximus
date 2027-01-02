// Draws small, distant objects as flat pictures that were taken of them from all around. From
// "Octahedral Impostors" (Brucks, 2018).

// Must match `ImpostorData` in impostors.rs.
struct Impostor {
    // A ball around the mesh.
    center: vec3f,
    radius: f32,
    // Its layer in the pictures.
    layer: u32,
    // 1 if it is made of thin parts, such as leaves.
    thin: u32,
    padding: vec2u,
}

// Must match the constants in impostors.rs.
const LEVELS = 4.0;
// How much wider than the ball a picture is, so that its edge stays empty.
const MARGIN = 1.06;

@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(2) var<storage, read> materials: array<Material>;
@group(0) @binding(3) var<storage, read> impostors: array<Impostor>;
@group(0) @binding(4) var<storage, read> stand_ins: array<StandIn>;
@group(0) @binding(5) var<uniform> view: View;
@group(0) @binding(6) var<storage, read_write> count: Count;
@group(0) @binding(7) var<storage, read_write> found: array<u32>;
@group(0) @binding(8) var<storage, read> chosen: array<u32>;
// Everything in the pictures is multiplied by how much of the pixel is covered.
// The rest are only the images of the material, and its own numbers are multiplied with them here.
// rgb: the root of the color, a: how much is covered
@group(0) @binding(9) var colors: texture_2d_array<f32>;
// xy: the direction, as seen from the camera, z: roughness, w: how metallic
@group(0) @binding(10) var shapes: texture_2d_array<f32>;
// x: how close, y: how much is covered
@group(0) @binding(11) var depths: texture_2d_array<f32>;
@group(0) @binding(12) var picture_sampler: sampler;
// See occlusion.rs.
@group(1) @binding(0) var pyramid: texture_2d<f32>;

struct Count {
    vertices: u32,
    instances: atomic<u32>,
    first_vertex: u32,
    first_instance: u32,
}

// The ball around what an object shows as an impostor. Its radius is 0 if the object has none in this frame.
fn ball_of(id: u32) -> vec4f {
    if id >= arrayLength(&objects) || stand_ins[id].impostor == 0u {
        return vec4f(0.0);
    }
    let object = objects[id];
    let impostor = impostors[stand_ins[id].impostor - 1u];
    let center = transform_point(object.model, impostor.center);
    let radius = impostor.radius * largest_scale(object.model);
    if !is_impostor(stand_ins[id].impostor, center, radius) {
        return vec4f(0.0);
    }
    if uses(USE_CULLING) {
        let reach = radius + sway_reach(object, center, radius);
        for (var i = 0u; i < 6u; i++) {
            if dot(view.planes[i], vec4f(center, 1.0)) < -reach {
                return vec4f(0.0);
            }
        }
    }
    return vec4f(center, radius);
}

@compute @workgroup_size(64)
fn choose(@builtin(global_invocation_id) id: vec3u) {
    if ball_of(id.x).w > 0.0 {
        found[atomicAdd(&count.instances, 1u)] = id.x;
    }
}

// The same without those behind what is drawn so far.
@compute @workgroup_size(64)
fn choose_seen(@builtin(global_invocation_id) id: vec3u) {
    let ball = ball_of(id.x);
    if ball.w > 0.0 && could_be_seen(pyramid, frame.view_projection, ball.xyz, ball.w) {
        found[atomicAdd(&count.instances, 1u)] = id.x;
    }
}

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) @interpolate(flat) object: u32,
    // The camera, and a point on the way to the surface, where the ball around the mesh has its
    // center at 0 and a radius of 1.
    @location(1) @interpolate(flat) eye: vec3f,
    @location(2) at: vec3f,
    @location(3) @interpolate(flat) views: vec3u,
    @location(4) @interpolate(flat) weights: vec3f,
    @location(5) @interpolate(flat) level: f32,
}

@vertex
fn vs_main(
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
) -> VertexOutput {
    let number = chosen[instance];
    let object = objects[number];
    let impostor = impostors[stand_ins[number].impostor - 1u];
    let center = transform_point(object.model, impostor.center);
    let radius = impostor.radius * largest_scale(object.model);
    let to_camera = frame.camera_position.xyz - center;
    let axes = impostor_axes(normalize(to_camera));
    let corner = vec2f(vec2u(vertex & 1u, vertex >> 1u)) * 2.0 - 1.0;
    // The ball looks a little larger than a disc through its center.
    let world = center + axes * corner * radius * 1.03;

    let rows = object.model;
    let inverse = 1.0 / dot(rows[0].xyz, cross(rows[1].xyz, rows[2].xyz)) / impostor.radius;
    let columns = mat3x3f(cross(rows[1].xyz, rows[2].xyz), cross(rows[2].xyz, rows[0].xyz),
        cross(rows[0].xyz, rows[1].xyz));
    let eye = columns * to_camera * inverse;

    let v = normalize(eye);
    let folded = v / (abs(v.x) + abs(v.y) + abs(v.z));
    var p = folded.xz;
    if folded.y < 0.0 {
        p = (1.0 - abs(p.yx)) * select(vec2f(-1.0), vec2f(1.0), p >= vec2f(0.0));
    }
    let grid = saturate(p * 0.5 + 0.5) * f32(IMPOSTOR_SIDES - 1u);
    let cell = min(floor(grid), vec2f(f32(IMPOSTOR_SIDES - 2u)));
    var part = grid - cell;
    var first = u32(cell.y) * IMPOSTOR_SIDES + u32(cell.x);
    // The three pictures around `v`, without going across the edges of the octahedron.
    var right = 1u;
    if p.x * p.y > 0.0 {
        part.x = 1.0 - part.x;
        first += 1u;
        right = ~0u;
    }

    var out: VertexOutput;
    // The picture leans with the wind, as far as the mesh bends at its top and bottom.
    let leaning = swayed(object, object.model, world, frame.jitter.z);
    out.clip_position = frame.view_projection * vec4f(leaning, 1.0);
    out.object = number;
    out.eye = eye;
    out.at = columns * (world - center) * inverse;
    out.views = vec3u(first, first + select(IMPOSTOR_SIDES, right, part.x > part.y),
        first + IMPOSTOR_SIDES + right);
    out.weights = vec3f(
        min(1.0 - part.x, 1.0 - part.y), abs(part.x - part.y), min(part.x, part.y));
    // For the pixels that are drawn, which upscaling makes more of later.
    let pixels = radius / length(to_camera) * frame.size.y / frame.slopes.y;
    // One size larger than fits, because blurry outlines cost more than a little flicker.
    out.level = clamp(log2(f32(IMPOSTOR_TILE) / max(pixels, 1.0)) - 1.0, 0.0, LEVELS - 1.0);
    return out;
}

struct FragmentOutput {
    @builtin(frag_depth) depth: f32,
    // The same as in gbuffer.wgsl.
    @location(0) color: vec4f,
    @location(1) normal: vec4f,
    @location(2) motion: vec2f,
    //#glow @location(3) glow: vec4f,
    //#traits @location(4) traits: vec2u,
    //#tiles @location(5) wanted: u32,
}

// From "Next Generation Post Processing in Call of Duty: Advanced Warfare" (Jimenez, 2014).
fn noise(pixel: vec2f) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2f(0.06711056, 0.00583715))));
}

@fragment
fn fs_main(in: VertexOutput) -> FragmentOutput {
    let object = objects[in.object];
    let impostor = impostors[stand_ins[in.object].impostor - 1u];
    let ray = in.at - in.eye;
    let edge = 0.5 * exp2(ceil(in.level)) / f32(IMPOSTOR_TILE);
    var color = vec4f(0.0);
    var normal = vec3f(0.0);
    var values = vec2f(0.0);
    var far = 0.0;
    for (var i = 0u; i < 3u; i++) {
        let direction = impostor_direction(in.views[i]);
        let axes = impostor_axes(direction);
        let start = dot(in.eye, direction);
        let slope = dot(ray, direction);
        let corner = vec2f(vec2u(in.views[i] % IMPOSTOR_SIDES, in.views[i] / IMPOSTOR_SIDES));
        // Where the ray meets the surface, starting from a plane through the center.
        var place = vec2f(0.0);
        var t = -start / slope;
        var gap = 0.0;
        var covered = 0.0;
        for (var step = 0; step < 4; step++) {
            let on_plane = (in.eye + ray * t) * axes / MARGIN;
            if any(abs(on_plane) > vec2f(1.0)) {
                covered = 0.0;
                break;
            }
            let inside = clamp(on_plane * vec2f(0.5, -0.5) + 0.5, vec2f(edge), vec2f(1.0 - edge));
            place = (corner + inside) / f32(IMPOSTOR_SIDES);
            let depth = textureSampleLevel(
                depths, picture_sampler, place, impostor.layer, in.level);
            covered = depth.y;
            if covered < 0.02 {
                break;
            }
            let next = ((depth.x / covered * 2.0 - 1.0) * MARGIN - start) / slope;
            gap = abs((next - t) * slope);
            t = next;
        }
        // A ray that passes by the surface never settles on it.
        if covered < 0.02 || (gap > 0.15 && impostor.thin == 0u) {
            continue;
        }
        let weight = in.weights[i];
        let seen = textureSampleLevel(colors, picture_sampler, place, impostor.layer, in.level);
        let shape = textureSampleLevel(shapes, picture_sampler, place, impostor.layer, in.level);
        let bent = (shape.xy / max(seen.a, 0.01)) * 2.0 - 1.0;
        let up = sqrt(max(1.0 - dot(bent, bent), 0.0));
        color += seen * weight;
        normal += (axes * bent + direction * up) * seen.a * weight;
        values += shape.zw * weight;
        far += t * seen.a * weight;
    }
    var least = 0.5;
    if impostor.thin == 1u {
        // Leaves cover a part of each pixel, and this is how many pixels show them. Upscaling
        // takes the average over several frames.
        let turn = select(0.0, f32(frame.number % 64u) * 5.588238, any(frame.jitter.xy != vec2f(0.0)));
        least = clamp(noise(in.clip_position.xy + turn), 0.05, 0.95);
    }
    if color.a < least {
        discard;
    }
    color = vec4f(color.rgb / color.a, color.a);
    values /= color.a;
    // A little closer to the light, because the mesh casts the shadow and isn't exactly here.
    let surface = in.eye + ray * (far / color.a) + normalize(normal) * 0.03;
    let place = impostor.center + surface * impostor.radius;
    let world = swayed(object, object.model, transform_point(object.model, place), frame.jitter.z);
    let before = swayed(object, object.previous_model,
        transform_point(object.previous_model, place), frame.wind.z);
    let clip = frame.view_projection * vec4f(world, 1.0);
    let previous = frame.previous_view_projection * vec4f(before, 1.0);
    let material = materials[object.material];
    var out: FragmentOutput;
    out.depth = clip.z / clip.w;
    out.color = vec4f(color.rgb * color.rgb * material.color, values.y * material.metallic);
    // A mirrored object is inside out.
    let side = sign(dot(object.model[0].xyz, cross(object.model[1].xyz, object.model[2].xyz)));
    out.normal = vec4f(
        encode_direction(normalize(transform_normal(object.model, normal) * side)),
        values.x * material.roughness, pack_leaf(translucency(material), material.dull, material.scatter));
    let now = clip.xy / clip.w - frame.jitter.xy;
    out.motion = (now - previous.xy / previous.w) * vec2f(0.5, -0.5);
    //#glow out.glow = vec4f(0.0);
    //#traits out.traits = vec2u(0u);
    //#tiles out.wanted = 0u;
    return out;
}
