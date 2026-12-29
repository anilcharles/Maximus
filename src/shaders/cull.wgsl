// Lists the objects that each view can see, and counts them in the view's indirect draws.

// Must match `MeshInfo` in visibility.rs.
struct MeshInfo {
    // A ball around the mesh.
    center: vec3f,
    radius: f32,
    draw: u32,
    first_slot: u32,
}

@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(2) var<storage, read> meshes: array<MeshInfo>;
@group(0) @binding(3) var<uniform> views: array<View, VIEWS>;
// Five numbers for each draw. The second is how many objects to draw.
@group(0) @binding(4) var<storage, read_write> draws: array<atomic<u32>>;
@group(0) @binding(5) var<storage, read_write> visible: array<u32>;

fn in_view(view: u32, center: vec3f, radius: f32) -> bool {
    for (var i = 0u; i < 6u; i++) {
        if dot(views[view].planes[i], vec4f(center, 1.0)) < -radius {
            return false;
        }
    }
    return true;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let object_count = arrayLength(&objects);
    if id.x >= object_count {
        return;
    }
    let object = objects[id.x];
    let mesh = meshes[object.mesh];
    let center = transform_point(object.model, mesh.center);
    let rows = mat3x3f(object.model[0].xyz, object.model[1].xyz, object.model[2].xyz);
    let axes = transpose(rows);
    let scale = max(length(axes[0]), max(length(axes[1]), length(axes[2])));
    let radius = mesh.radius * scale;

    let view_count = select(1u, VIEWS, uses(USE_SHADOWS));
    let draws_per_view = arrayLength(&draws) / (VIEWS * 5u);
    for (var view = 0u; view < view_count; view++) {
        if uses(USE_CULLING) && !in_view(view, center, radius) {
            continue;
        }
        let draw = (view * draws_per_view + mesh.draw) * 5u;
        let slot = atomicAdd(&draws[draw + 1u], 1u);
        visible[view * object_count + mesh.first_slot + slot] = id.x;
    }
}
