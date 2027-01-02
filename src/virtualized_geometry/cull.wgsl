// Chooses the clusters to draw: first the objects in view, then the clusters of each. A cluster is
// drawn if it is exact enough and the simpler ones made from it are not. From "A Deep Dive into
// Nanite Virtualized Geometry" (Karis et al., 2021).
//
// With occlusion culling, this happens twice in a frame. First come the objects that were seen in the
// last frame, without the clusters that were hidden in it. Those wait. Once the rest is drawn, they are
// compared with it, and so are the clusters of objects that came into sight. So nothing is ever missing.

@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(2) var<storage, read> meshes: array<ClusteredMesh>;
@group(0) @binding(3) var<uniform> params: Params;
@group(0) @binding(4) var<storage, read_write> chunks: array<Chunk>;
@group(0) @binding(5) var<storage, read_write> arguments: Arguments;
@group(0) @binding(6) var<storage, read> clusters: array<Cluster>;
@group(0) @binding(7) var<storage, read_write> visible: array<VisibleCluster>;
// Apart from `arguments`, because a buffer can't be written by the dispatch that it starts.
@group(0) @binding(8) var<storage, read_write> dispatch: vec3u;
// The kind of each batch of objects.
@group(0) @binding(9) var<storage, read> kinds: array<u32>;
@group(0) @binding(10) var<storage, read> cluster_data: array<u32>;
// The corners of the chosen triangles: the place in `visible` times 256, plus the number of the
// vertex in its cluster. So a vertex that several triangles share is only moved once.
@group(0) @binding(11) var<storage, read_write> indices: array<u32>;
// What can be drawn instead of each object.
@group(0) @binding(12) var<storage, read> stand_ins: array<StandIn>;

// See `seen` in cull.wgsl.
@group(1) @binding(0) var<storage, read> seen: array<u32>;
// How far away the farthest thing in each part of the picture is, in smaller and smaller sizes.
@group(1) @binding(1) var pyramid: texture_2d<f32>;

fn in_view(center: vec3f, radius: f32) -> bool {
    for (var i = 0u; i < 6u; i++) {
        if dot(params.planes[i], vec4f(center, 1.0)) < -radius {
            return false;
        }
    }
    return true;
}

@compute @workgroup_size(64)
fn cull_objects(@builtin(global_invocation_id) id: vec3u) {
    if id.x < arrayLength(&objects) {
        add_object(id.x);
    }
}

@compute @workgroup_size(64)
fn cull_seen_objects(@builtin(global_invocation_id) id: vec3u) {
    if id.x < arrayLength(&objects) && seen[id.x] != 0u {
        add_object(id.x);
    }
}

@compute @workgroup_size(64)
fn cull_new_objects(@builtin(global_invocation_id) id: vec3u) {
    if id.x < arrayLength(&objects) && seen[id.x] == 2u {
        add_object(id.x);
    }
}

fn add_object(id: u32) {
    let object = objects[id];
    // The last group of 64 can reach into the see-through ones, which come after all others.
    if object.batch == SEE_THROUGH {
        return;
    }
    let mesh = meshes[object.mesh];
    let center = transform_point(object.model, mesh.bounds.xyz);
    let scale = largest_scale(object.model);
    let radius = mesh.bounds.w * scale;
    // The same as in the other cull.wgsl, which lists those that are drawn whole.
    let whole = mesh.radius * scale + sway_reach(object, center, mesh.radius * scale);
    if !in_view(center, radius + sway_reach(object, center, radius))
        || is_impostor(stand_ins[id].impostor, center, mesh.radius * scale)
        || is_voxels(stand_ins[id], 0u, vec4f(0.0), object.model)
        || is_drawn_whole(mesh.simple_error, center, whole, scale) {
        return;
    }
    let count = (mesh.cluster_count + CHUNK - 1u) / CHUNK;
    let first = atomicAdd(&arguments.chunk_count, count);
    for (var i = 0u; i < count; i++) {
        if first + i < arrayLength(&chunks) {
            chunks[first + i] = Chunk(id, mesh.first_cluster + i * CHUNK, kinds[object.batch]);
        } else {
            atomicAdd(&arguments.lost, CHUNK);
        }
    }
}

// How many groups of `cull_clusters` to run.
@compute @workgroup_size(1)
fn count_chunks() {
    let count = min(atomicLoad(&arguments.chunk_count), arrayLength(&chunks));
    // A dispatch has at most 65535 groups in each direction, so large counts take rows.
    dispatch = vec3u(min(count, ROW), (count + ROW - 1u) / ROW, 1u);
}

// True if a surface that is this far from the real one looks different. All clusters of a group get
// the same answer, because they have the same ball. Otherwise there would be cracks.
fn is_too_coarse(ball: vec4f, error: f32, model: array<vec4f, 3>, scale: f32) -> bool {
    let center = transform_point(model, ball.xyz);
    let distance = length(center - frame.camera_position.xyz) - ball.w * scale;
    return error * scale > params.error_per_meter * max(distance, frame.slopes.z);
}

// True if small.wgsl is faster at drawing a cluster. It can't draw what reaches behind the camera.
fn is_small(center: vec3f, radius: f32) -> bool {
    let nearest = -(frame.view * vec4f(center, 1.0)).z - radius;
    return nearest > frame.slopes.z
        && radius * frame.size.y < params.small * nearest * frame.slopes.y;
}

struct Found {
    // Exact enough, not more exact than needed, and in view.
    is_wanted: bool,
    kind: u32,
    id: u32,
    number: u32,
    center: vec3f,
    radius: f32,
}

fn find(group: vec3u, index: u32) -> Found {
    var found: Found;
    let at = group.y * ROW + group.x;
    if at >= min(atomicLoad(&arguments.chunk_count), arrayLength(&chunks)) {
        return found;
    }
    let chunk = chunks[at];
    let object = objects[chunk.object];
    let mesh = meshes[object.mesh];
    let number = chunk.first_cluster + index;
    if number >= mesh.first_cluster + mesh.cluster_count {
        return found;
    }
    let cluster = clusters[number];
    let scale = largest_scale(object.model);
    if is_too_coarse(cluster.own_ball, cluster.own_error, object.model, scale)
        || !is_too_coarse(cluster.parent_ball, cluster.parent_error, object.model, scale) {
        return found;
    }
    let center = transform_point(object.model, cluster.bounds.xyz);
    var radius = cluster.bounds.w * scale;
    radius += sway_reach(object, center, radius);
    return Found(in_view(center, radius), chunk.kind, chunk.object, number, center, radius);
}

@compute @workgroup_size(CHUNK)
fn cull_clusters(
    @builtin(workgroup_id) group: vec3u,
    @builtin(local_invocation_index) index: u32,
) {
    let found = find(group, index);
    if found.is_wanted {
        choose(found);
    }
}

// The pyramid is that of the last frame here.
@compute @workgroup_size(CHUNK)
fn cull_seen_clusters(
    @builtin(workgroup_id) group: vec3u,
    @builtin(local_invocation_index) index: u32,
) {
    let found = find(group, index);
    if !found.is_wanted {
        return;
    }
    if !could_be_seen(pyramid, frame.previous_view_projection, found.center, found.radius) {
        let place = atomicAdd(&arguments.waiting, 1u);
        if place < params.most_waiting {
            visible[params.first_waiting + place] = VisibleCluster(found.id, found.number);
            return;
        }
        // No room to wait, so it is drawn.
    }
    choose(found);
}

@compute @workgroup_size(CHUNK)
fn cull_new_clusters(
    @builtin(workgroup_id) group: vec3u,
    @builtin(local_invocation_index) index: u32,
) {
    let found = find(group, index);
    if found.is_wanted
        && could_be_seen(pyramid, frame.view_projection, found.center, found.radius) {
        choose(found);
    }
}

// How many groups of `cull_waiting_clusters` to run.
@compute @workgroup_size(1)
fn count_waiting() {
    let count = (min(atomicLoad(&arguments.waiting), params.most_waiting) + 63u) / 64u;
    dispatch = vec3u(min(count, ROW), (count + ROW - 1u) / ROW, 1u);
}

@compute @workgroup_size(64)
fn cull_waiting_clusters(
    @builtin(workgroup_id) group: vec3u,
    @builtin(local_invocation_index) index: u32,
) {
    let at = (group.y * ROW + group.x) * 64u + index;
    if at >= min(atomicLoad(&arguments.waiting), params.most_waiting) {
        return;
    }
    let one = visible[params.first_waiting + at];
    let object = objects[one.object];
    let bounds = clusters[one.cluster].bounds;
    let center = transform_point(object.model, bounds.xyz);
    var radius = bounds.w * largest_scale(object.model);
    radius += sway_reach(object, center, radius);
    if could_be_seen(pyramid, frame.view_projection, center, radius) {
        choose(Found(true, kinds[object.batch], one.object, one.cluster, center, radius));
    }
}

// Adds a cluster to what is drawn.
fn choose(found: Found) {
    let cluster = clusters[found.number];
    let kind = found.kind;
    let triangles = cluster.counts >> 16u;
    if kind < 2u && is_small(found.center, found.radius) {
        let slot = atomicAdd(&arguments.small, 1u);
        if slot < params.first.w {
            visible[params.first.w * 3u + slot] = VisibleCluster(found.id, found.number);
            atomicAdd(&arguments.triangles, triangles);
            return;
        }
    }
    let slot = atomicAdd(&arguments.clusters[kind], 1u);
    if slot >= params.first.w {
        atomicSub(&arguments.clusters[kind], 1u);
        atomicAdd(&arguments.lost, 1u);
        return;
    }
    let place = params.first[kind] + slot;
    visible[place] = VisibleCluster(found.id, found.number);
    let first_index = arguments.draws[kind].first_index;
    var end = arrayLength(&indices);
    if kind < 2u {
        end = arguments.draws[kind + 1u].first_index;
    }
    let at_index = first_index
        + atomicAdd(&arguments.draws[kind].index_count, triangles * 3u);
    if at_index + triangles * 3u > end {
        // The draw goes on to the end, so what is left of its part gets triangles of no size.
        // Taking the count back instead could leave gaps that show what an earlier frame drew.
        for (var i = at_index; i < end; i++) {
            indices[i] = place * 256u;
        }
        atomicAdd(&arguments.lost, 1u);
        return;
    }
    let first_triangle = cluster.first + (cluster.counts & 0xffffu);
    for (var i = 0u; i < triangles; i++) {
        let packed = cluster_data[first_triangle + i];
        for (var corner = 0u; corner < 3u; corner++) {
            indices[at_index + i * 3u + corner] =
                place * 256u + ((packed >> (corner * 8u)) & 0xffu);
        }
    }
    atomicAdd(&arguments.triangles, triangles);
}

// Keeps each draw within its own part of `indices`, also when more was asked for.
@compute @workgroup_size(1)
fn clamp_draws() {
    for (var kind = 0u; kind < 3u; kind++) {
        var end = arrayLength(&indices);
        if kind < 2u {
            end = arguments.draws[kind + 1u].first_index;
        }
        let room = end - arguments.draws[kind].first_index;
        let asked = atomicLoad(&arguments.draws[kind].index_count);
        atomicStore(&arguments.draws[kind].index_count, min(asked, room));
    }
}
