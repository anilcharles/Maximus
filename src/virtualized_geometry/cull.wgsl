// Chooses the clusters to draw: first the objects in view, then the clusters of each. A cluster is
// drawn if it is exact enough and the simpler ones made from it are not. From "A Deep Dive into
// Nanite Virtualized Geometry" (Karis et al., 2021).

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
    if id.x >= arrayLength(&objects) {
        return;
    }
    let object = objects[id.x];
    // The last group of 64 can reach into the see-through ones, which come after all others.
    if object.batch == SEE_THROUGH {
        return;
    }
    let mesh = meshes[object.mesh];
    let center = transform_point(object.model, mesh.bounds.xyz);
    let scale = largest_scale(object.model);
    let radius = mesh.bounds.w * scale;
    if !in_view(center, radius + sway_reach(object, center, radius))
        || is_impostor(stand_ins[id.x].impostor, center, mesh.radius * scale)
        || is_voxels(stand_ins[id.x], 0u, vec4f(0.0), object.model) {
        return;
    }
    let count = (mesh.cluster_count + CHUNK - 1u) / CHUNK;
    let first = atomicAdd(&arguments.chunk_count, count);
    for (var i = 0u; i < count; i++) {
        if first + i < arrayLength(&chunks) {
            chunks[first + i] = Chunk(id.x, mesh.first_cluster + i * CHUNK, kinds[object.batch]);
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

@compute @workgroup_size(CHUNK)
fn cull_clusters(
    @builtin(workgroup_id) group: vec3u,
    @builtin(local_invocation_index) index: u32,
) {
    let at = group.y * ROW + group.x;
    if at >= min(atomicLoad(&arguments.chunk_count), arrayLength(&chunks)) {
        return;
    }
    let chunk = chunks[at];
    let object = objects[chunk.object];
    let mesh = meshes[object.mesh];
    let number = chunk.first_cluster + index;
    if number >= mesh.first_cluster + mesh.cluster_count {
        return;
    }
    let cluster = clusters[number];
    let scale = largest_scale(object.model);
    if is_too_coarse(cluster.own_ball, cluster.own_error, object.model, scale)
        || !is_too_coarse(cluster.parent_ball, cluster.parent_error, object.model, scale) {
        return;
    }
    let center = transform_point(object.model, cluster.bounds.xyz);
    let radius = cluster.bounds.w * scale;
    if !in_view(center, radius + sway_reach(object, center, radius)) {
        return;
    }
    let triangles = cluster.counts >> 16u;
    if chunk.kind < 2u && is_small(center, radius + sway_reach(object, center, radius)) {
        let slot = atomicAdd(&arguments.small, 1u);
        if slot < params.first.w {
            visible[params.first.w * 3u + slot] = VisibleCluster(chunk.object, number);
            atomicAdd(&arguments.triangles, triangles);
            return;
        }
    }
    let slot = atomicAdd(&arguments.clusters[chunk.kind], 1u);
    if slot >= params.first.w {
        atomicSub(&arguments.clusters[chunk.kind], 1u);
        atomicAdd(&arguments.lost, 1u);
        return;
    }
    let place = params.first[chunk.kind] + slot;
    visible[place] = VisibleCluster(chunk.object, number);
    let first_index = arguments.draws[chunk.kind].first_index;
    var end = arrayLength(&indices);
    if chunk.kind < 2u {
        end = arguments.draws[chunk.kind + 1u].first_index;
    }
    let at_index = first_index
        + atomicAdd(&arguments.draws[chunk.kind].index_count, triangles * 3u);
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
