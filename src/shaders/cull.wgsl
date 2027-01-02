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

// Which objects the camera saw in the last frame.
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

fn add(view: u32, id: u32, mesh: MeshInfo, chosen: u32) {
    let draws_per_view = arrayLength(&draws) / (VIEWS * 5u);
    let slots_per_view = arrayLength(&visible) / VIEWS;
    var lod = chosen;
    if lod < mesh.copied_lods {
        // Nothing is drawn with this one. It only counts the objects.
        let slot = atomicAdd(&draws[(view * draws_per_view + mesh.draw + lod) * 5u + 1u], 1u);
        let first = lod * mesh.part_count;
        if slot < bitcast<vec4u>(copies[mesh.first_entry + first]).w {
            visible[view * slots_per_view + mesh.first_slot + lod * mesh.object_count + slot] = id;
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
    let list = view * slots_per_view + mesh.first_slot + lod * mesh.object_count;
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
        if view == 0u && is_impostor(stand_ins[id.x].impostor, center, still)
            || is_voxels(stand_ins[id.x], view, views[view].detail, object.model) {
            continue;
        }
        if uses(USE_CULLING) && !in_view(view, center, radius) {
            continue;
        }
        var lod = 0u;
        if uses(USE_LOD) {
            lod = choose_lod(view, mesh, distance, scale);
        }
        add(view, id.x, mesh, lod);
    }
}

// False if everything in the box around an object is behind what is drawn so far.
fn could_be_seen(center: vec3f, radius: f32) -> bool {
    var low = vec2f(1.0);
    var high = vec2f(-1.0);
    var nearest = 0.0;
    for (var i = 0u; i < 8u; i++) {
        let side = vec3f(f32(i & 1u), f32((i >> 1u) & 1u), f32(i >> 2u)) * 2.0 - 1.0;
        let clip = views[0].view_projection * vec4f(center + side * radius, 1.0);
        // It reaches behind the camera, or closer than anything can be drawn.
        if clip.z >= clip.w || clip.w <= 0.0 {
            return true;
        }
        let place = clip.xyz / clip.w;
        low = min(low, place.xy);
        high = max(high, place.xy);
        nearest = max(nearest, place.z);
    }
    // From the top left.
    let first = saturate(vec2f(low.x, -high.y) * 0.5 + 0.5);
    let last = saturate(vec2f(high.x, -low.y) * 0.5 + 0.5);
    let size = vec2f(textureDimensions(pyramid));
    let pixels = (last - first) * size;
    // It then covers at most three pixels in each direction.
    let level = min(u32(max(ceil(log2(max(max(pixels.x, pixels.y), 1.0) * 0.5)), 0.0)),
        textureNumLevels(pyramid) - 1u);
    // Asking for the size of a level gave that of another object's level on a software graphics card.
    let small = max(textureDimensions(pyramid) >> vec2u(level), vec2u(1u));
    let from_pixel = min(vec2u(first * vec2f(small)), small - 1u);
    let to_pixel = min(vec2u(last * vec2f(small)), small - 1u);
    var farthest = 1.0;
    for (var y = from_pixel.y; y <= to_pixel.y; y++) {
        for (var x = from_pixel.x; x <= to_pixel.x; x++) {
            farthest = min(farthest, textureLoad(pyramid, vec2u(x, y), level).r);
        }
    }
    // Depth is reversed: what is closer has more.
    return nearest >= farthest;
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
        || !could_be_seen(center, radius) {
        seen[id.x] = 0u;
        return;
    }
    if seen[id.x] != 0u {
        // It is drawn already.
        return;
    }
    seen[id.x] = 1u;
    var lod = 0u;
    if uses(USE_LOD) {
        let distance = max(length(center - frame.camera_position.xyz) - radius, 0.0);
        lod = choose_lod(0u, mesh, distance, scale);
    }
    add(LATE_VIEW, id.x, mesh, lod);
}
