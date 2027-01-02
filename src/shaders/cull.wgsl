// Lists the objects that each view can see, and counts them in the view's indirect draws.


@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(2) var<storage, read> meshes: array<MeshInfo>;
@group(0) @binding(3) var<uniform> views: array<View, VIEWS>;
// Five numbers for each draw. The second is how many objects to draw.
@group(0) @binding(4) var<storage, read_write> draws: array<atomic<u32>>;
@group(0) @binding(5) var<storage, read_write> visible: array<u32>;
@group(0) @binding(6) var<storage, read> materials: array<Material>;
// What can be drawn instead of each object.
@group(0) @binding(7) var<storage, read> stand_ins: array<StandIn>;

// Which objects the camera saw in the last frame. After `find_late`: 1 for those that it still sees,
// and 2 for those that it didn't see before.
@group(0) @binding(8) var<storage, read_write> seen: array<u32>;
// How far away the farthest thing in each part of the picture is, in smaller and smaller sizes.
@group(0) @binding(9) var pyramid: texture_2d<f32>;
// See `IS_COPY` in common.wgsl.
@group(0) @binding(10) var<storage, read> copies: array<vec4f>;

// Without its technique, or enough lamps, nothing looks at what is in a view.
fn is_drawn(view: u32) -> bool {
    if view == 0u {
        return true;
    }
    if view == LATE_VIEW {
        // `find_late` makes its list.
        return false;
    }
    if view < FIRST_LAMP_VIEW {
        // The sun shines through fog and on water, smoke and dust, where no virtual shadow map looks.
        return uses(USE_SHADOWS) && frame.lens.z > 0.0;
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

// True if a part of the sun's shadow map has all of it from the last frame.
fn is_kept(view: u32, center: vec3f, radius: f32) -> bool {
    if view == 0u || view >= FIRST_LAMP_VIEW {
        return false;
    }
    let from_sun = views[view].view_projection;
    let place = (from_sun * vec4f(center, 1.0)).xy;
    let across = radius * length(vec3f(from_sun[0].x, from_sun[1].x, from_sun[2].x));
    let kept = views[view].kept;
    return all(place - across > kept.xy) && all(place + across < kept.zw);
}

// Parts of a terrain are larger than this, in meters, and hardly anything else is.
const LARGE = 20.0;

// The simplest version that looks the same in this view.
fn choose_lod(view: u32, mesh: MeshInfo, distance: f32, scale: f32) -> u32 {
    let error = select(views[view].detail.xy, views[view].ground.xy, mesh.radius * scale > LARGE);
    let allowed = (error.x * distance + error.y) / scale;
    var lod = mesh.lod_count - 1u;
    while lod > 0u && mesh.errors[lod / 4u][lod % 4u] > allowed {
        lod--;
    }
    return lod;
}

fn add(view: u32, id: u32, mesh: MeshInfo, chosen: u32) {
    let draws_per_view = arrayLength(&draws) / (VIEWS * 5u);
    var lod = chosen;
    if lod < mesh.copied_lods {
        // Nothing is drawn with this one. It only counts the objects.
        let counter = (view * draws_per_view + mesh.draw + lod) * 5u;
        let slot = atomicAdd(&draws[counter + 1u], 1u);
        let first = lod * mesh.part_count;
        if slot < bitcast<vec4u>(copies[mesh.first_entry + first]).w {
            visible[atomicLoad(&draws[counter + 4u]) + slot] = id;
            for (var part = first; part < first + mesh.part_count; part++) {
                let count = bitcast<vec4u>(copies[mesh.first_entry + part]).z;
                let draw = (view * draws_per_view + mesh.first_part + part) * 5u;
                atomicAdd(&draws[draw + 1u], count);
            }
            return;
        }
        // There are more than an instance can count, so this one has to be simpler.
        lod = mesh.copied_lods;
    }
    let draw = (view * draws_per_view + mesh.draw + lod) * 5u;
    let slot = atomicAdd(&draws[draw + 1u], 1u);
    // Only the views that are in use have lists.
    let list = atomicLoad(&draws[draw + 4u]);
    visible[list + slot] = id;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= arrayLength(&objects) {
        return;
    }
    let object = objects[id.x];
    if object.batch == SEE_THROUGH {
        return;
    }
    let mesh = meshes[object.batch];
    let center = transform_point(object.model, mesh.center);
    let scale = largest_scale(object.model);
    let still = mesh.radius * scale;
    let radius = still + sway_reach(object, center, still);

    // The bulb that is drawn around a lamp would block all of its light.
    let glows = materials[object.material].emission > 0.0;
    let distance = max(length(center - frame.camera_position.xyz) - radius, 0.0);
    for (var view = 0u; view < VIEWS; view++) {
        if !is_drawn(view) || (glows && view >= FIRST_LAMP_VIEW) {
            continue;
        }
        if view == 0u && uses(USE_OCCLUSION) && seen[id.x] == 0u {
            continue;
        }
        if view == 0u && (is_impostor(stand_ins[id.x].impostor, center, still)
                || !is_drawn_whole(mesh.errors[2].w, center, radius, scale))
            || is_voxels(stand_ins[id.x], view, views[view].detail, object.model) {
            continue;
        }
        if uses(USE_CULLING) && !in_view(view, center, radius) {
            continue;
        }
        if is_kept(view, center, radius) {
            continue;
        }
        // Smaller than what may be wrong. Only shadows have this for every distance.
        if uses(USE_LOD) && radius < 0.5 * views[view].detail.y {
            continue;
        }
        var lod = 0u;
        if uses(USE_LOD) {
            lod = choose_lod(view, mesh, distance, scale);
        }
        add(view, id.x, mesh, lod);
    }
}

// Lists what the camera sees, but didn't in the last frame, and remembers what it sees now.
@compute @workgroup_size(64)
fn find_late(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= arrayLength(&objects) {
        return;
    }
    let object = objects[id.x];
    if object.batch == SEE_THROUGH {
        return;
    }
    let mesh = meshes[object.batch];
    let center = transform_point(object.model, mesh.center);
    let scale = largest_scale(object.model);
    let still = mesh.radius * scale;
    let radius = still + sway_reach(object, center, still);
    if is_impostor(stand_ins[id.x].impostor, center, still)
        || is_voxels(stand_ins[id.x], 0u, views[0].detail, object.model) || !in_view(0u, center, radius)
        || !could_be_seen(pyramid, views[0].view_projection, center, radius) {
        seen[id.x] = 0u;
        return;
    }
    if seen[id.x] != 0u {
        // It is drawn already.
        seen[id.x] = 1u;
        return;
    }
    seen[id.x] = 2u;
    if !is_drawn_whole(mesh.errors[2].w, center, radius, scale) {
        return;
    }
    var lod = 0u;
    if uses(USE_LOD) {
        let distance = max(length(center - frame.camera_position.xyz) - radius, 0.0);
        lod = choose_lod(0u, mesh, distance, scale);
    }
    add(LATE_VIEW, id.x, mesh, lod);
}
