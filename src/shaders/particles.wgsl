//#use particle_paths
//#use particle_look
// Draws particles on the lit picture. particle_place.wgsl finds where they are and lights them, and
// particle_sort.wgsl puts them in order.

@group(0) @binding(4) var<storage, read> items: array<Item>;
@group(0) @binding(5) var<storage, read> order: array<u32>;
@group(0) @binding(6) var<storage, read> materials: array<Material>;
@group(0) @binding(7) var depth_texture: texture_depth_2d;

const NEAR_PUFF = 0.1;

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    // From -1 to 1
    @location(0) place: vec2f,
    @location(1) @interpolate(flat) item: u32,
    @location(2) distance: f32,
    @location(3) @interpolate(flat) alpha: f32,
}

@vertex
fn vs_main(
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) index: u32,
) -> VertexOutput {
    let item = items[order[index]];
    let kind = item.kind & 0xffu;
    let corner = array(vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(-1.0, 1.0), vec2f(-1.0, 1.0),
        vec2f(1.0, -1.0), vec2f(1.0, 1.0))[vertex];
    let right = vec3f(frame.view[0].x, frame.view[1].x, frame.view[2].x);
    let up = vec3f(frame.view[0].y, frame.view[1].y, frame.view[2].y);
    let from_camera = item.position - frame.camera_position.xyz;
    let distance = max(length(from_camera), 1e-3);
    let direction = from_camera / distance;

    // Never smaller than a pixel, but fainter instead.
    let pixel = 2.0 * frame.slopes.y * frame.size.w * distance;
    let radius = max(item.radius, pixel * 0.7);
    var alpha = item.alpha * item.radius / radius;
    var position: vec3f;
    if is_line(kind) {
        let way = item.tail - item.position;
        let side = cross(way, direction);
        let across = select(right, normalize(side), dot(side, side) > 1e-10);
        let along = normalize(cross(direction, across));
        let end = select(item.position, item.tail, corner.y < 0.0);
        let toward = select(1.0, -1.0, dot(along, way) > 0.0);
        position = end + across * corner.x * radius + along * corner.y * toward * radius;
    } else {
        alpha *= item.radius / radius;
        if kind == SMOKE || kind == FIRE {
            // Not suddenly gone when the camera goes through it.
            alpha *= saturate((distance - NEAR_PUFF) / item.radius);
        }
        // A splash is flat.
        let high = select(1.0, 0.4, kind == SPLASH);
        position = item.position + (right * corner.x + up * corner.y * high) * radius;
    }
    var out: VertexOutput;
    out.clip_position = frame.view_projection * vec4f(position, 1.0);
    out.place = corner;
    out.item = order[index];
    out.distance = out.clip_position.w;
    out.alpha = alpha;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4f {
    var item = items[in.item];
    item.alpha = in.alpha;
    let kind = item.kind & 0xffu;
    let color = particle_color(item, materials[emitters[item.kind >> 8u].material].color);
    let behind = view_distance(textureLoad(depth_texture, vec2u(in.clip_position.xy), 0));
    let is_puff = kind == SMOKE || kind == FIRE;
    if behind <= in.distance && !is_puff {
        discard;
    }
    if is_line(kind) {
        let shape = (1.0 - in.place.x * in.place.x) * in.alpha;
        if kind == RAIN {
            // A drop shows what is behind it upside down, which mostly is the bright sky.
            let light = color * (item.around * 0.3 + item.sun * 0.15);
            return vec4f((light * item.fog.a + item.fog.rgb) * shape, shape * 0.6);
        }
        let spark = spark_shape(item, in.place.x, in.place.y) * in.alpha;
        return vec4f(spark_glow(item, color) * spark * item.fog.a, 0.0);
    }
    let middle = dot(in.place, in.place);
    if middle >= 1.0 {
        discard;
    }
    // Where it meets something, there is no hard edge.
    var soft = 1.0;
    if is_puff {
        soft = saturate((behind - in.distance) / (item.radius * 0.7) + 0.1);
        if behind <= in.distance - item.radius * 0.1 || soft <= 0.0 {
            discard;
        }
    }
    let right = vec3f(frame.view[0].x, frame.view[1].x, frame.view[2].x);
    let up = vec3f(frame.view[0].y, frame.view[1].y, frame.view[2].y);
    let back = vec3f(frame.view[0].z, frame.view[1].z, frame.view[2].z);
    var offset = vec3f(in.place, 0.0);
    if is_puff {
        // So that it looks the same from a camera that is turned.
        offset = right * in.place.x + up * in.place.y;
    }
    let look = look_at_puff(item, color, offset);
    let alpha = look.alpha * soft;
    var light = color / PI * (item.around + item.sun);
    if kind == DUST {
        // They glitter, so they are brighter than a wall of the same color.
        light *= 3.0;
    } else if kind == SMOKE {
        // Round, and brighter towards the sun.
        let sun = frame.sun_direction.xyz;
        let side = vec3f(dot(right, sun), dot(up, sun), dot(back, sun));
        let normal = normalize(vec3f(in.place + (look.wisps - 0.5) * 0.8, sqrt(1.0 - middle) + 0.2));
        let lit = 0.35 + 0.65 * saturate(dot(normal, side) * 0.6 + 0.4);
        light = color / PI * (item.around + item.sun * lit * 2.0);
    } else if kind == FIRE {
        light = vec3f(0.0);
    }
    return vec4f((light * item.fog.a + item.fog.rgb) * alpha + look.glow * soft * item.fog.a, alpha);
}
