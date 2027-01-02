// Moves the vertices of a mesh with the bones that they follow, for this frame and the one before it.

// Must match `Job` in skinning.rs. All are places in the buffers.
struct Job {
    count: u32,
    // The first of its vertices before the bones move them.
    source: u32,
    // The joints now, and in the previous frame.
    joints: u32,
    joints_before: u32,
    // Where the vertices go. Those of the previous frame follow.
    target_vertex: u32,
    // Where the shapes of its face start, or NONE. First, for each vertex, where its moves are.
    shapes: u32,
    // How strong each shape is, now and in the previous frame, in the list of joints.
    strengths: u32,
    strengths_before: u32,
}

const NONE = 0xffffffffu;

@group(0) @binding(0) var<uniform> job: Job;
// `SkinVertex` in skeleton.rs, 10 numbers each.
@group(0) @binding(1) var<storage, read> sources: array<u32>;
// The rows of each transform.
@group(0) @binding(2) var<storage, read> joints: array<vec4f>;
// `Vertex` in mesh.rs, 6 numbers each.
@group(0) @binding(3) var<storage, read_write> vertices: array<f32>;
// See `packed` in faces.rs.
@group(0) @binding(4) var<storage, read> shapes: array<u32>;

fn source_vector(at: u32) -> vec3f {
    return bitcast<vec3f>(vec3u(sources[at], sources[at + 1u], sources[at + 2u]));
}

fn put(vertex: u32, position: vec3f, normal: vec3f) {
    let at = vertex * 6u;
    vertices[at] = position.x;
    vertices[at + 1u] = position.y;
    vertices[at + 2u] = position.z;
    vertices[at + 3u] = normal.x;
    vertices[at + 4u] = normal.y;
    vertices[at + 5u] = normal.z;
}

// What the face adds to a vertex. Must match `shaped` in faces.rs.
struct Moved {
    position: vec3f,
    normal: vec3f,
}

fn moved_by_face(vertex: u32, first_strength: u32) -> Moved {
    var moved = Moved(vec3f(0.0), vec3f(0.0));
    if job.shapes == NONE {
        return moved;
    }
    let end = shapes[job.shapes + vertex + 1u];
    for (var at = shapes[job.shapes + vertex]; at < end; at += 5u) {
        let first = unpack2x16float(shapes[at]);
        let shape = shapes[at] & 0xffffu;
        let strength = joints[first_strength * 3u + shape / 4u][shape % 4u];
        if strength != 0.0 {
            moved.position += strength * bitcast<vec3f>(vec3u(shapes[at + 2u], shapes[at + 3u], shapes[at + 4u]));
            moved.normal += strength * vec3f(first.y, unpack2x16float(shapes[at + 1u]));
        }
    }
    return moved;
}

// Must match `SkinVertex::moved` in skeleton.rs.
fn move_vertex(at: u32, first_joint: u32, vertex: u32, face: Moved) {
    let position = source_vector(at) + face.position;
    let normal = source_vector(at + 3u) + face.normal;
    let numbers = vec4u(
        sources[at + 6u] & 0xffffu, sources[at + 6u] >> 16u,
        sources[at + 7u] & 0xffffu, sources[at + 7u] >> 16u);
    let weights = vec4f(unpack2x16unorm(sources[at + 8u]), unpack2x16unorm(sources[at + 9u]));
    var x = vec4f(0.0);
    var y = vec4f(0.0);
    var z = vec4f(0.0);
    for (var i = 0u; i < 4u; i++) {
        let joint = (first_joint + numbers[i]) * 3u;
        x += joints[joint] * weights[i];
        y += joints[joint + 1u] * weights[i];
        z += joints[joint + 2u] * weights[i];
    }
    let place = vec4f(position, 1.0);
    let moved = vec3f(dot(x, place), dot(y, place), dot(z, place));
    // What keeps it at a right angle to the surface even if a bone is stretched.
    let across = mat3x3f(cross(y.xyz, z.xyz), cross(z.xyz, x.xyz), cross(x.xyz, y.xyz));
    let side = select(-1.0, 1.0, dot(x.xyz, across[0]) >= 0.0);
    let turned = vec3f(
        dot(across[0], normal), dot(across[1], normal), dot(across[2], normal)) * side;
    let length = length(turned);
    put(vertex, moved, select(vec3f(0.0, 1.0, 0.0), turned / max(length, 1e-30), length > 0.0));
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= job.count {
        return;
    }
    let source = (job.source + id.x) * 10u;
    move_vertex(source, job.joints, job.target_vertex + id.x, moved_by_face(id.x, job.strengths));
    move_vertex(
        source, job.joints_before, job.target_vertex + job.count + id.x,
        moved_by_face(id.x, job.strengths_before));
}
