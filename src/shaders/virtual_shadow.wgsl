
// Comes after shadow.wgsl. Draws into many pages at once: each instance is an object in a page.
@group(0) @binding(10) var<uniform> sun: SunPages;
@group(0) @binding(11) var<storage, read> pages: array<PageToDraw>;
@group(0) @binding(12) var<storage, read> pairs: array<vec2u>;

struct PageVertex {
    @builtin(position) clip_position: vec4f,
    // Nothing may reach into the pages next to it.
    @builtin(clip_distances) inside: array<f32, 4>,
}

// `place` is where something is in a page, from 0 to 1 with its border.
fn in_page(page: PageToDraw, place: vec2f, depth: f32) -> PageVertex {
    let corner = vec2f(vec2u(page.slot % ATLAS_PAGES.x, page.slot / ATLAS_PAGES.x));
    let uv = (corner + place) / vec2f(ATLAS_PAGES);
    var out: PageVertex;
    out.clip_position = vec4f(uv * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), depth, 1.0);
    out.inside = array<f32, 4>(place.x, 1.0 - place.x, place.y, 1.0 - place.y);
    return out;
}

fn on_page(position: vec3f, page: PageToDraw) -> PageVertex {
    let on_map = on_sun_map(sun, position);
    let place = on_map.xy / page_size(page.level) - vec2f(page.place);
    let texels = place * f32(PAGE_INSIDE) + f32(PAGE_BORDER);
    return in_page(page, texels / f32(PAGE_INSIDE + 2u * PAGE_BORDER), on_map.z);
}

@vertex
fn vs_page(
    @location(0) position: vec3f,
    @builtin(instance_index) instance: u32,
) -> PageVertex {
    let pair = pairs[instance];
    return on_page(place_now(objects[pair.x], position), pages[pair.y]);
}

struct PageCutoutVertex {
    @builtin(position) clip_position: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) material: u32,
    @location(2) position: vec3f,
    @location(3) normal: vec3f,
    @location(4) @interpolate(flat) object: u32,
    @builtin(clip_distances) inside: array<f32, 4>,
}

@vertex
fn vs_page_cutout(
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
) -> PageCutoutVertex {
    let pair = pairs[instance];
    let object = &objects[pair.x];
    let world = place_now(*object, position);
    let place = on_page(world, pages[pair.y]);
    var out: PageCutoutVertex;
    out.clip_position = place.clip_position;
    out.inside = place.inside;
    out.uv = image_place(*object, uvs[vertex], position, normal);
    out.material = (*object).material;
    out.position = world;
    out.object = pair.x;
    out.normal = transform_normal((*object).model, normal);
    return out;
}

// Empties a page before anything is drawn into it.
@vertex
fn vs_empty(
    @builtin(vertex_index) vertex: u32,
    @builtin(instance_index) instance: u32,
) -> PageVertex {
    return in_page(pages[instance], vec2f(vec2u(vertex & 1u, vertex >> 1u)), 1.0);
}
