// Lists the objects that each view can see, and counts them in the view's indirect draws.

// Must match `MeshInfo` in visibility.rs. There is one for each batch of objects.
struct MeshInfo {
    // A ball around the mesh.
    center: vec3f,
    radius: f32,
    draw: u32,
    first_slot: u32,
    object_count: u32,
    lod_count: u32,
    // How far each simpler version is from the full mesh.
    errors: array<vec4f, 2>,
}

@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(2) var<storage, read> meshes: array<MeshInfo>;
@group(0) @binding(3) var<uniform> views: array<View, VIEWS>;
// Five numbers for each draw. The second is how many objects to draw.
@group(0) @binding(4) var<storage, read_write> draws: array<atomic<u32>>;
@group(0) @binding(5) var<storage, read_write> visible: array<u32>;
@group(0) @binding(6) var<storage, read> materials: array<Material>;
// Which impostor can be drawn instead of each object, counted from 1. 0 is none.
@group(0) @binding(7) var<storage, read> stand_ins: array<u32>;

// Without its technique, or enough lamps, nothing looks at what is in a view.
fn is_drawn(view: u32) -> bool {
    if view == 0u {
        return true;
    }
    if view < FIRST_LAMP_VIEW {
        return uses(USE_SHADOWS);
    }
    let lamp = frame.shadowed_lamps[(view - FIRST_LAMP_VIEW) / 6u];
    return uses(USE_LAMPSHADOWS) && lamp < frame.light_count;
}

fn in_view(view: u32, center: vec3f, radius: f32) -> bool {
    for (var i = 0u; i < 6u; i++) {
        if dot(views[view].planes[i], vec4f(center, 1.0)) < -radius {
            return false;
        }
    }
    return true;
}

// The simplest version that looks the same in this view.
fn choose_lod(view: u32, mesh: MeshInfo, distance: f32, scale: f32) -> u32 {
    let detail = views[view].detail;
    let allowed = (detail.x * distance + detail.y) / scale;
    var lod = mesh.lod_count - 1u;
    while lod > 0u && mesh.errors[lod / 4u][lod % 4u] > allowed {
        lod--;
    }
    return lod;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= arrayLength(&objects) {
        return;
    }
    let object = objects[id.x];
    let mesh = meshes[object.batch];
    let center = transform_point(object.model, mesh.center);
    let scale = largest_scale(object.model);
    let radius = mesh.radius * scale;

    // The bulb that is drawn around a lamp would block all of its light.
    let glows = materials[object.material].emission > 0.0;
    let draws_per_view = arrayLength(&draws) / (VIEWS * 5u);
    let slots_per_view = arrayLength(&visible) / VIEWS;
    let distance = max(length(center - frame.camera_position.xyz) - radius, 0.0);
    for (var view = 0u; view < VIEWS; view++) {
        if !is_drawn(view) || (glows && view >= FIRST_LAMP_VIEW) {
            continue;
        }
        if view == 0u && is_impostor(stand_ins[id.x], center, radius) {
            continue;
        }
        if uses(USE_CULLING) && !in_view(view, center, radius) {
            continue;
        }
        var lod = 0u;
        if uses(USE_LOD) {
            lod = choose_lod(view, mesh, distance, scale);
        }
        let draw = (view * draws_per_view + mesh.draw + lod) * 5u;
        let slot = atomicAdd(&draws[draw + 1u], 1u);
        let list = view * slots_per_view + mesh.first_slot + lod * mesh.object_count;
        visible[list + slot] = id.x;
    }
}
