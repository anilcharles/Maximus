//#use fluid
// Finds the cells of a grid that something solid goes through, with a ray along each axis.

@group(0) @binding(1) var world: acceleration_structure;
@group(0) @binding(36) var result: texture_storage_3d<rgba16float, write>;

// Must match the masks in rays.rs: no leaves, and nothing that glows.
const SOLID = 5u;

@compute @workgroup_size(4, 4, 4)
fn find_solid(@builtin(global_invocation_id) id: vec3u) {
    let middle = fluid.corner + (vec3f(id) + 0.5) * fluid.cell;
    var found = false;
    for (var axis = 0; axis < 3 && !found; axis++) {
        var way = vec3f(0.0);
        way[axis] = fluid.cell;
        var query: ray_query;
        let flags = RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_CULL_NO_OPAQUE;
        rayQueryInitialize(&query, world, RayDesc(flags, SOLID, 0.0, 1.0, middle - way * 0.5, way));
        while rayQueryProceed(&query) {}
        found = rayQueryGetCommittedIntersection(&query).kind != RAY_QUERY_INTERSECTION_NONE;
    }
    textureStore(result, id, vec4f(f32(found)));
}
