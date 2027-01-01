// Finds out which objects cast a shadow into which pages: first how many for each mesh, then where
// the list of each starts, then the lists.

@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(2) var<storage, read> meshes: array<MeshInfo>;
@group(0) @binding(3) var<uniform> sun: SunPages;
@group(0) @binding(4) var<storage, read> pages: array<PageToDraw>;
// Five numbers for each draw. The second is how many times to draw it, and the last where its list
// starts.
@group(0) @binding(5) var<storage, read_write> draws: array<atomic<u32>>;
@group(0) @binding(6) var<storage, read_write> pairs: array<vec2u>;

fn go_through(id: u32, writes: bool) {
    if id >= arrayLength(&objects) {
        return;
    }
    let object = objects[id];
    if object.batch == SEE_THROUGH {
        return;
    }
    let mesh = meshes[object.batch];
    let scale = largest_scale(object.model);
    let place = transform_point(object.model, mesh.center);
    let radius = mesh.radius * scale + sway_reach(object, place, mesh.radius * scale);
    let center = on_sun_map(sun, place).xy;
    for (var i = 0u; i < sun.page_count; i++) {
        let page = pages[i];
        let size = page_size(page.level);
        let low = vec2f(page.place) * size;
        let around = size * f32(PAGE_BORDER) / f32(PAGE_INSIDE);
        let nearest = clamp(center, low - around, low + size + around);
        if distance(center, nearest) > radius {
            continue;
        }
        if radius < size / f32(PAGE_INSIDE) * 0.5 {
            // Its shadow would be smaller than a texel.
            continue;
        }
        var lod = 0u;
        if uses(USE_LOD) {
            // Wrong by at most two texels, which the soft edge of a shadow hides.
            let allowed = 2.0 * size / f32(PAGE_INSIDE) / scale;
            lod = mesh.lod_count - 1u;
            while lod > 0u && mesh.errors[lod / 4u][lod % 4u] > allowed {
                lod--;
            }
        }
        let draw = (mesh.draw + lod) * 5u;
        if !writes {
            atomicAdd(&draws[draw + 1u], 1u);
            continue;
        }
        let first = atomicLoad(&draws[draw + 4u]);
        if first != ~0u {
            let slot = atomicAdd(&draws[draw + 1u], 1u);
            pairs[first + slot] = vec2u(id, i);
        }
    }
}

@compute @workgroup_size(64)
fn count_pairs(@builtin(global_invocation_id) id: vec3u) {
    go_through(id.x, false);
}

@compute @workgroup_size(1)
fn make_room() {
    var first = 0u;
    for (var draw = 0u; draw < arrayLength(&draws) / 5u; draw++) {
        let count = atomicExchange(&draws[draw * 5u + 1u], 0u);
        // What doesn't fit is left out.
        let fits = first + count <= arrayLength(&pairs);
        atomicStore(&draws[draw * 5u + 4u], select(~0u, first, fits));
        first += select(0u, count, fits);
    }
}

@compute @workgroup_size(64)
fn write_pairs(@builtin(global_invocation_id) id: vec3u) {
    go_through(id.x, true);
}
