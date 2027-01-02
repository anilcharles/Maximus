//#use roofs
// Looks down from the sky at each place around the camera.

@group(0) @binding(1) var world: acceleration_structure;
@group(0) @binding(2) var<storage, read_write> heights: array<vec2u>;

// Must match the masks in rays.rs: no leaves, which rain gets through, and nothing that glows.
const SOLID = 5u;

@compute @workgroup_size(8, 8)
fn find(@builtin(global_invocation_id) id: vec3u) {
    let row = id.y * roofs.stride + roofs.first;
    if row >= u32(ROOF_SIDE) {
        return;
    }
    let low = roofs.middle[id.z].xy - ROOF_SIDE / 2;
    let cell = low + ((vec2i(i32(id.x), i32(row)) - low) & vec2i(ROOF_SIDE - 1));
    let place = (vec2f(cell) + 0.5) * roof_cell(id.z);
    var query: ray_query;
    let from_sky = vec3f(place.x, roofs.top, place.y);
    rayQueryInitialize(&query, world,
        RayDesc(RAY_FLAG_CULL_NO_OPAQUE, SOLID, 0.0, 5000.0, from_sky, vec3f(0.0, -1.0, 0.0)));
    while rayQueryProceed(&query) {}
    let hit = rayQueryGetCommittedIntersection(&query);
    let height = select(roofs.top - hit.t, -1e9, hit.kind == RAY_QUERY_INTERSECTION_NONE);
    heights[roof_slot(id.z, cell)] = vec2u(bitcast<u32>(height), roof_name(cell));
}
