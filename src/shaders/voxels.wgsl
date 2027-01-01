// Draws distant leaves as voxels the size of a pixel. See voxels.rs.

// Must match `Voxel` in voxels.rs.
struct Voxel {
    place: vec2u,
    directions: u32,
    color: u32,
}

// Must match `MeshData` in voxels.rs.
struct VoxelMesh {
    // The box around it, which the places of its voxels are parts of.
    low: vec3f,
    first: u32,
    size: vec3f,
    count: u32,
    // How much surface all of its voxels stand for.
    area: f32,
    two_sided: u32,
    padding: vec2u,
}

struct Chunk {
    object: u32,
    first: u32,
}

// Must match the constants in voxels.rs.
const VOXEL_VIEWS = 1u + CASCADES;
const CHUNK = 128u;
const MOST_CHUNKS = 262144u;
const PER_PIXEL = 1.5;

@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(2) var<storage, read> stand_ins: array<StandIn>;
@group(0) @binding(3) var<storage, read> meshes: array<VoxelMesh>;
@group(0) @binding(4) var<storage, read> materials: array<Material>;
@group(0) @binding(5) var<storage, read> voxels: array<Voxel>;
@group(0) @binding(6) var<storage, read> chunks: array<Chunk>;
@group(0) @binding(7) var<uniform> view: View;
@group(0) @binding(8) var<uniform> views: array<View, VIEWS>;
// Four numbers for each view. The second is how many chunks it draws. Then, for each view, how many it
// wanted in the last frame, and for each how many it wants in this one.
@group(0) @binding(9) var<storage, read_write> draws: array<atomic<u32>>;
@group(0) @binding(10) var<storage, read_write> found: array<Chunk>;

fn in_view(number: u32, center: vec3f, radius: f32) -> bool {
    for (var i = 0u; i < 6u; i++) {
        if dot(views[number].planes[i], vec4f(center, 1.0)) < -radius {
            return false;
        }
    }
    return true;
}

// How many voxels of an object cover as much as its mesh, where a pixel is this wide.
fn voxels_for(mesh: VoxelMesh, scale: f32, pixel: f32) -> u32 {
    let wanted = PER_PIXEL * mesh.area * scale * scale / (pixel * pixel);
    return u32(clamp(ceil(wanted), 1.0, f32(mesh.count)));
}

@compute @workgroup_size(64)
fn choose(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= arrayLength(&objects) || stand_ins[id.x].voxels == 0u {
        return;
    }
    let object = objects[id.x];
    let stand_in = stand_ins[id.x];
    let mesh = meshes[stand_in.voxels - 1u];
    let center = transform_point(object.model, stand_in.center);
    let scale = largest_scale(object.model);
    let still = stand_in.radius * scale;
    let radius = still + sway_reach(object, center, still);
    for (var number = 0u; number < VOXEL_VIEWS; number++) {
        if number > 0u && (!uses(USE_SHADOWS) || frame.lens.z <= 0.0) {
            return;
        }
        if number == 0u && is_impostor(stand_in.impostor, center, still) {
            continue;
        }
        if !is_voxels(stand_in, number, views[number].detail, object.model)
            || uses(USE_CULLING) && !in_view(number, center, radius) {
            continue;
        }
        let pixel = voxel_pixel(stand_in, number, views[number].detail, object.model);
        let count = (voxels_for(mesh, scale, pixel) + CHUNK - 1u) / CHUNK;
        atomicAdd(&draws[VOXEL_VIEWS * 5u + number], count);
        // If there is no room for all, every object gets fewer, so that none is missing.
        let last = atomicLoad(&draws[VOXEL_VIEWS * 4u + number]);
        let room = min(0.95 * f32(MOST_CHUNKS) / f32(max(last, 1u)), 1.0);
        let drawn = min(u32(f32(count) * room + select(chance(id.x), 0.0, room == 1.0)), count);
        let first = atomicAdd(&draws[number * 4u + 1u], drawn);
        for (var i = 0u; i < drawn && first + i < MOST_CHUNKS; i++) {
            found[number * MOST_CHUNKS + first + i] = Chunk(id.x, i * CHUNK);
        }
    }
}

// Draws no more than there was room for.
@compute @workgroup_size(1)
fn finish() {
    for (var number = 0u; number < VOXEL_VIEWS; number++) {
        atomicMin(&draws[number * 4u + 1u], MOST_CHUNKS);
        let wanted = atomicExchange(&draws[VOXEL_VIEWS * 5u + number], 0u);
        atomicStore(&draws[VOXEL_VIEWS * 4u + number], wanted);
    }
}

fn unpack_direction(packed: vec2f) -> vec3f {
    let y = 1.0 - abs(packed.x) - abs(packed.y);
    let fold = max(-y, 0.0);
    return normalize(vec3f(
        packed.x - select(-fold, fold, packed.x >= 0.0), y,
        packed.y - select(-fold, fold, packed.y >= 0.0)));
}

// The same number from 0 to 1 for the same voxel, in every frame.
fn chance(number: u32) -> f32 {
    var h = number * 0x9e3779b9u;
    h = (h ^ (h >> 16u)) * 0x85ebca6bu;
    h = (h ^ (h >> 13u)) * 0xc2b2ae35u;
    return f32((h ^ (h >> 16u)) >> 8u) / 16777216.0;
}

struct Found {
    // False if its surface is seen so much from the side that fewer voxels cover as much.
    is_drawn: bool,
    object: u32,
    place: vec3f,
    world: vec3f,
    normal: vec3f,
    color: vec4f,
    surface: vec2f,
}

// `to_sun` is only used for views of the sun's shadow.
fn find(vertex: u32, instance: u32, number: u32, to_sun: vec3f) -> Found {
    var out: Found;
    let chunk = chunks[number * MOST_CHUNKS + instance];
    let object = objects[chunk.object];
    let stand_in = stand_ins[chunk.object];
    let mesh = meshes[stand_in.voxels - 1u];
    let scale = largest_scale(object.model);
    let pixel = voxel_pixel(stand_in, number, view.detail, object.model);
    let count = voxels_for(mesh, scale, pixel);
    let at = chunk.first + vertex;
    if at >= count {
        return out;
    }
    let voxel = voxels[mesh.first + at];
    let inside = vec3f(
        f32(voxel.place.x & 0xffffu), f32(voxel.place.x >> 16u), f32(voxel.place.y & 0xffffu)) / 65535.0;
    out.place = mesh.low + inside * mesh.size;
    out.world = swayed(object, object.model, transform_point(object.model, out.place), frame.jitter.z);
    let side = sign(dot(object.model[0].xyz, cross(object.model[1].xyz, object.model[2].xyz)));
    let packed = unpack4x8snorm(voxel.directions);
    let facing = normalize(transform_normal(object.model, unpack_direction(packed.xy))) * side;
    let to_camera = frame.camera_position.xyz - out.world;
    let to_viewer = select(to_sun, normalize(to_camera), number == 0u);
    let front = dot(facing, to_viewer);
    // Each stands for this many pixels, if it faces the viewer.
    var pixels = PER_PIXEL * mesh.area * scale * scale / (f32(count) * pixel * pixel);
    if number == 0u {
        let own = length(to_camera) * 2.0 * frame.slopes.y / frame.size.y;
        pixels *= pixel * pixel / (own * own);
    }
    let covers = pixels * select(max(front, 0.0), abs(front), mesh.two_sided != 0u);
    if chance(at) >= covers {
        return out;
    }
    out.is_drawn = true;
    out.object = chunk.object;
    out.normal = normalize(transform_normal(object.model, unpack_direction(packed.zw)))
        * side * select(-1.0, 1.0, front >= 0.0);
    out.color = unpack4x8unorm(voxel.color);
    out.surface = unpack4x8unorm(voxel.place.y).zw;
    return out;
}

// Outside of every picture.
const NOWHERE = vec4f(2.0, 2.0, 0.5, 1.0);

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) @interpolate(flat) color: vec4f,
    @location(1) @interpolate(flat) normal: vec4f,
    @location(2) @interpolate(flat) motion: vec2f,
}

@vertex
fn vs_camera(
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = NOWHERE;
    let voxel = find(vertex, instance, 0u, vec3f(0.0));
    if !voxel.is_drawn {
        return out;
    }
    let object = objects[voxel.object];
    let clip = frame.view_projection * vec4f(voxel.world, 1.0);
    let still = transform_point(object.previous_model, voxel.place);
    let before = swayed(object, object.previous_model, still, frame.wind.z);
    let previous = frame.previous_view_projection * vec4f(before, 1.0);
    let material = materials[object.material];
    out.clip_position = clip;
    // Images of colors are stored as screens show them.
    let c = voxel.color.rgb;
    let color = select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
    out.color = vec4f(color * material.color, voxel.surface.y * material.metallic);
    out.normal = vec4f(encode_direction(voxel.normal), voxel.surface.x * material.roughness,
        pack_leaf(translucency(material), material.dull, material.scatter));
    let now = clip.xy / clip.w - frame.jitter.xy;
    out.motion = (now - previous.xy / previous.w) * vec2f(0.5, -0.5);
    return out;
}

@vertex
fn vs_sun(
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
) -> @builtin(position) vec4f {
    let voxel = find(vertex, instance, u32(view.detail.z), frame.sun_direction.xyz);
    if !voxel.is_drawn {
        return NOWHERE;
    }
    return view.view_projection * vec4f(voxel.world, 1.0);
}

struct FragmentOutput {
    // The same as in gbuffer.wgsl.
    @location(0) color: vec4f,
    @location(1) normal: vec4f,
    @location(2) motion: vec2f,
    //#glow @location(3) glow: vec4f,
    //#traits @location(4) traits: vec2u,
    //#tiles @location(5) wanted: u32,
}

@fragment
fn fs_camera(in: VertexOutput) -> FragmentOutput {
    var out: FragmentOutput;
    out.color = in.color;
    out.normal = in.normal;
    out.motion = in.motion;
    //#glow out.glow = vec4f(0.0);
    //#traits out.traits = vec2u(0u);
    //#tiles out.wanted = 0u;
    return out;
}
