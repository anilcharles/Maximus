// Shared by every shader. Comes after the USE_ constants from settings.rs.

// Must match `LEVELS` and `COUNT` in probes.rs.
const PROBE_LEVELS = 5u;
const PROBE_COUNT = vec3i(16, 8, 16);
const PROBES_PER_LEVEL = 2048u;
const PROBES = PROBES_PER_LEVEL * PROBE_LEVELS;

// Must match `FrameUniform` in renderer.rs.
struct Frame {
    // From the world to the screen, now and in the previous frame.
    view_projection: mat4x4f,
    inverse_view_projection: mat4x4f,
    previous_view_projection: mat4x4f,
    // From the world to the camera. x: right, y: up, z: towards the viewer.
    view: mat4x4f,
    // xy: how far the edges of the picture are from its center, at a distance of 1.
    // z: the closest distance that is drawn. w: half a pixel of the finished picture, at a distance
    // of 1.
    slopes: vec4f,
    // xy: how far the whole picture is moved to the side, for temporal upscaling. z: the time in
    // seconds. w: 1 if nothing is drawn where the sky would be.
    jitter: vec4f,
    camera_position: vec4f,
    // Towards the sun, normalized. w: the sun's radius as an angle.
    sun_direction: vec4f,
    // w: how much of it the air spreads around the sun
    sun_color: vec4f,
    // w: exposure
    zenith: vec4f,
    // w: how quickly fog hides things
    horizon: vec4f,
    // Light from the sky on surfaces facing down, sideways and up.
    // Without an HDRI, the first three: facing down, sideways and up. With one, spherical harmonics.
    sky_irradiance: array<vec4f, 9>,
    // The HDRI. x: 1 if there is one, y: its turn in radians, z: its strength, w: 1 if it is seen
    // behind the scene.
    map: vec4f,
    // The size in pixels, and 1 / size.
    size: vec4f,
    // xyz: the first cell of each grid of probes. w: how far apart they are, or 0 for no probes.
    probe_levels: array<vec4f, PROBE_LEVELS>,
    // The probes to light in this frame. x: the first, y: how many, z: how many earlier times
    // still count. With demandprobes: how many frames still count, and w: how many times at least.
    probe_turn: vec4u,
    light_count: u32,
    // The techniques that are on: USE_SKY and so on.
    settings: u32,
    number: u32,
    // Only for the path tracer: the sample being drawn.
    sample: u32,
    // The lamps that cast shadows. The largest number there is stands for none.
    shadowed_lamps: vec2u,
    // 1 if the lit picture of the previous frame is known.
    has_history: u32,
    // The most earlier frames that shadows of lamps are kept for.
    longest: u32,
    // xy: `jitter` in the previous frame. z: how far the picture is moved up to keep upright lines
    // upright, as a slope. w: 1 if the path tracer draws everything around the camera
    previous_jitter: vec4f,
    // x: 1 / how many meters up it takes fog to get about a third as thick, or 0 if it doesn't.
    // y: how much of the sky is covered by clouds, z: how high they start
    // w: how much longer a picture is seen that is drawn than one that is shown, as some are made up
    air: vec4f,
    // xy: how fast the wind blows along x and z, in meters a second. z: `jitter.z`, the time, in the
    // previous frame. w: how large a pixel is for reading the images of materials, in pixels
    wind: vec4f,
    // What film.wgsl and tonemap.wgsl do to the finished picture. First x: how much bright things
    // glow, y: contrast, z: saturation, w: how much darker the corners are.
    // Then rgb: how much stronger each color gets, a: grain.
    // Then x: 1 for the tones of film, y: how bright the screen gets, if the white of a page is 1.
    look: array<vec4f, 3>,
    // x: how large the blur of what is out of focus gets, as a part of the picture's height, for
    // each unit of 1 / meters. y: how far away the picture is sharp, or 0 for what is in its middle
    // z: 1 if the usual shadow map of the sun is needed, also with virtual shadow maps
    // w: 1 if so many lamps overlap that Many Lights only looks at some of them for each pixel
    lens: vec4f,
    // How much there is on what lies below the sky, each from 0 to 1. x: water, y: snow, z: how many drops fall
    // into it. w: 1 if it is known what has a roof
    weather: vec4f,
    // x: with virtualized geometry, the largest error that can't be seen, for each meter from the
    // camera. Otherwise 0.
    savings: vec4f,
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(20) var environment: texture_2d<f32>;
@group(0) @binding(21) var environment_sampler: sampler;

const CASCADES = 4u;
const SHADOWED_LAMPS = 2u;
// The camera, then the parts of the sun's shadow, then six sides for each lamp with a shadow.
const FIRST_LAMP_VIEW = 1u + CASCADES;
// What the camera sees, but didn't in the last frame.
const LATE_VIEW = FIRST_LAMP_VIEW + SHADOWED_LAMPS * 6u;
const VIEWS = LATE_VIEW + 1u;

// Must match `ViewData` in visibility.rs.
struct View {
    view_projection: mat4x4f,
    planes: array<vec4f, 6>,
    // The largest error that can't be seen: x for each meter from the camera, plus y.
    // z: which view it is.
    detail: vec4f,
    // The same for what is as large as the ground. Only x and y.
    ground: vec4f,
    // The lowest and highest corner of what a part of the sun's shadow map already shows.
    kept: vec4f,
    padding: array<vec4f, 3>,
}

// Must match `MeshInfo` in visibility.rs. There is one for each batch of objects.
struct MeshInfo {
    // A ball around the mesh.
    center: vec3f,
    radius: f32,
    draw: u32,
    first_slot: u32,
    object_count: u32,
    lod_count: u32,
    // How far each simpler version is from the full mesh. The last one is for `is_drawn_whole`.
    errors: array<vec4f, 3>,
    // How many versions are drawn as copies of parts, how many parts each has, which draw the first
    // part has, and where it is in `copies`. The parts of the next version follow.
    copied_lods: u32,
    part_count: u32,
    first_part: u32,
    first_entry: u32,
}

// Drawing an object from copies of its parts, such as a tree from its twigs. Each part of each batch
// has an entry: where the list of objects starts, where the places of its copies are, how many those
// are, and how many objects can have them. Must match visibility.rs.
//
// The number of an instance then has the entry in it, because it is all that a shader gets to know.
const IS_COPY = 0x80000000u;
const IS_LATE_COPY = 0x40000000u;
const COPY_ENTRY_SHIFT = 18u;
const COPY_ENTRIES = 0xfffu;

// The sun's shadow with virtual shadow maps: a map for each level, twice as large as the one before
// and as detailed as its pages are. Must match the constants in virtual_shadows.rs.
const SUN_LEVELS = 10u;
// How many pages of each level there can be, around the camera, in both directions.
const SUN_WINDOW = 64u;
const PAGE_INSIDE = 120u;
const PAGE_BORDER = 4u;
const ATLAS_PAGES = vec2u(64u, 32u);

// Must match `SunPages` in virtual_shadows.rs.
struct SunPages {
    // From the world to the map: meters to the right and up, and how far from the sun.
    to_map: array<vec4f, 3>,
    // xy: the first page of each level that can be there.
    windows: array<vec4i, SUN_LEVELS>,
    // How many levels to go up, for pages that would not all fit.
    coarser: f32,
    // How many are drawn at once.
    page_count: u32,
    padding: vec2u,
}

// Must match `PageToDraw` in virtual_shadows.rs.
struct PageToDraw {
    // Which page of its level it is, and where it is in the atlas.
    place: vec2i,
    level: u32,
    slot: u32,
}

fn on_sun_map(sun: SunPages, position: vec3f) -> vec3f {
    return transform_point(sun.to_map, position);
}

// In meters.
fn page_size(level: u32) -> f32 {
    return 0.25 * f32(1u << level);
}

// Where a page is in the table. No two pages around the camera have the same place.
fn page_entry(level: u32, page: vec2i) -> u32 {
    let wrapped = vec2u(page & vec2i(i32(SUN_WINDOW) - 1));
    return (level * SUN_WINDOW + wrapped.y) * SUN_WINDOW + wrapped.x;
}

// The `batch` of an object that is see-through, which is drawn by glass.wgsl.
const SEE_THROUGH = 0xffffffffu;

const IS_TILED = 1u;
const MOVES = 2u;

// Must match `ObjectData` in scene_data.rs. The transforms are stored as rows.
struct Object {
    model: array<vec4f, 3>,
    previous_model: array<vec4f, 3>,
    material: u32,
    // Where its mesh is, and which objects it is drawn with.
    mesh: u32,
    batch: u32,
    // IS_TILED if images repeat on it every meter, instead of being stretched over it, and MOVES if it can move.
    tiled: u32,
    // How much it gives way to the wind.
    sway: f32,
    // How many meters one can see into water. For other things, how deep others are pressed into them.
    clear: f32,
    // How many vertices after each one it is as it was in the previous frame. 0 if it doesn't bend.
    before: u32,
    // From 0 to 1.
    random: f32,
}

// Must match `MaterialData` in scene_data.rs.
struct Material {
    color: vec3f,
    roughness: f32,
    metallic: f32,
    emission: f32,
    // Places in the array of images, counted from 1. 0 is none.
    // x: the color, and in the upper half the small bumps
    // y: how rough and metallic it is, then a byte for where it is cut out: 255 times the least
    // alpha that is solid, and one for how much light shines through it, also times 255
    images: vec2u,
    // How much weaker it mirrors than most things, if it isn't metal.
    dull: f32,
    // The nodes that it is made of, and where their settings start. 0 is none.
    graph: u32,
    parameters: u32,
    // How far light gets inside of it, in meters.
    scatter: f32,
}

// Must match `LightData` in scene_data.rs.
struct Light {
    position: vec3f,
    range: f32,
    color: vec3f,
    // The radius of what shines, in meters. 0 is a single point.
    size: f32,
    // Which way it shines, if it isn't `SHINES_ALL_AROUND`.
    direction: vec3f,
    kind: u32,
    // Half of a rectangle's width, with its direction. Of a cone, x and y turn the cosine of an angle into
    // how much shines there, before it is squared, and z is the cosine at its edge.
    side: vec3f,
    // Half of a rectangle's height.
    half_height: f32,
}

const SHINES_ALL_AROUND = 0u;
const SHINES_IN_CONE = 1u;
const SHINES_FROM_RECTANGLE = 2u;

const PI = 3.14159265;

struct Surface {
    position: vec3f,
    normal: vec3f,
    // Towards the camera.
    view: vec3f,
    color: vec3f,
    roughness: f32,
    metallic: f32,
    // How much of the light that isn't mirrored shines through to the other side.
    translucent: f32,
    // How much weaker it mirrors than most things, if it isn't metal.
    dull: f32,
    // How far light gets inside of it, in meters.
    scatter: f32,
    // Some of what follows is not 0. Only materials made of nodes have it: see `pack_traits`.
    special: bool,
    // How much stronger it mirrors than most things, if it isn't metal. From 0 to 1.
    shiny: f32,
    // How much of the light from all around doesn't get to it.
    occluded: f32,
    // How much clear varnish is on it, and how rough that is.
    coat: f32,
    coat_roughness: f32,
    // Which way it is brushed, and how much longer that makes what it mirrors, from -1 to 1. Below 0
    // it is longer across.
    along: vec3f,
    stretch: f32,
    // How much it is like cloth, which is bright at its edges.
    fuzz: f32,
    // The color of that fuzz, or of light that was inside of it.
    tint: vec3f,
    // It is made of strands, which go `along`, from their root to their end.
    hair: bool,
    // How much light gets around among them, and how much shines through from behind.
    messy: f32,
    backlit: f32,
}

fn uses(technique: u32) -> bool {
    return (frame.settings & technique) != 0u;
}

fn transform_point(rows: array<vec4f, 3>, point: vec3f) -> vec3f {
    let p = vec4f(point, 1.0);
    return vec3f(dot(rows[0], p), dot(rows[1], p), dot(rows[2], p));
}

// How far something this high above the ground bends in a wind of 10 meters a second.
fn bend(height: f32) -> f32 {
    let square = height * height;
    // As much as a tree, plus what counts for grass.
    return 0.01 * square / (1.0 + 0.12 * height) + 0.3 * square / (1.0 + 3.0 * square);
}

// Where the wind has moved a point of an object to. All parts of a tree stand on the same place, and
// so they bend together.
fn swayed(object: Object, place: array<vec4f, 3>, point: vec3f, time: f32) -> vec3f {
    let speed = length(frame.wind.xy);
    if !uses(USE_WIND) || object.sway <= 0.0 || speed <= 0.0 {
        return point;
    }
    let foot = vec3f(place[0].w, place[1].w, place[2].w);
    let height = max(point.y - foot.y, 0.0);
    let along = vec3f(frame.wind.x, 0.0, frame.wind.y) / speed;
    let strength = object.sway * speed * 0.1;
    // Gusts cross the land with the wind.
    let gust = dot(foot, along) * 0.13 - time * speed * 0.13;
    let push = 0.55 + 0.3 * sin(gust) + 0.15 * sin(gust * 2.7 + foot.z * 0.21);
    let own = dot(foot.xz, vec2f(3.7, 5.3));
    let swing = sin(time * 2.1 + own);
    let across = sin(time * 1.5 + own * 1.7);
    let far = bend(height) * strength;
    let by = (along * (push + 0.3 * swing) + vec3f(-along.z, 0.0, along.x) * 0.25 * across) * far;
    // Leaves and twigs tremble, each with those around it.
    let tremble = sin(point.yzx * vec3f(2.3, 3.1, 2.7) + point.zxy * 1.9 + time * vec3f(6.1, 7.3, 5.3))
        * (0.02 * min(height, 1.0) * strength * push);
    // What bends also gets lower.
    let lower = dot(by, by) / max(2.0 * height, 0.1);
    return point + by + tremble - vec3f(0.0, lower, 0.0);
}

// The most that the wind can move anything of an object that is in a ball. Must match `sway_reach`
// in virtual_shadows.rs.
fn sway_reach(object: Object, center: vec3f, radius: f32) -> f32 {
    if !uses(USE_WIND) || object.sway <= 0.0 {
        return 0.0;
    }
    let strength = object.sway * length(frame.wind.xy) * 0.1;
    let height = max(center.y + radius - object.model[1].w, 0.0);
    return (bend(height) * 1.5 + 0.05) * strength;
}

// Correct for any scaling. Not normalized.
fn transform_normal(rows: array<vec4f, 3>, normal: vec3f) -> vec3f {
    let x = rows[0].xyz;
    let y = rows[1].xyz;
    let z = rows[2].xyz;
    return vec3f(dot(cross(y, z), normal), dot(cross(z, x), normal), dot(cross(x, y), normal));
}

fn largest_scale(model: array<vec4f, 3>) -> f32 {
    let axes = transpose(mat3x3f(model[0].xyz, model[1].xyz, model[2].xyz));
    return max(length(axes[0]), max(length(axes[1]), length(axes[2])));
}

// What can be drawn instead of an object's mesh. Must match `StandIn` in scene_data.rs.
struct StandIn {
    // A ball around what its voxels are made from.
    center: vec3f,
    radius: f32,
    // Which impostor and which voxels, counted from 1. 0 is none.
    impostor: u32,
    voxels: u32,
    // The smallest pixels that they are drawn for, without its scale. See `finest` in voxels.rs.
    finest: f32,
    padding: u32,
}

// How wide a pixel is where an object is, in the camera's picture or a part of the sun's shadow.
// `detail` is the one of that view.
fn voxel_pixel(stand_in: StandIn, view: u32, detail: vec4f, model: array<vec4f, 3>) -> f32 {
    if view != 0u {
        return detail.y;
    }
    let center = transform_point(model, stand_in.center);
    let away = length(center - frame.camera_position.xyz) - stand_in.radius * largest_scale(model);
    return max(away, 0.0) * 2.0 * frame.slopes.y / frame.size.y;
}

// True if a view draws an object as voxels: where its triangles are hardly longer than a pixel.
// Lamps never do.
fn is_voxels(stand_in: StandIn, view: u32, detail: vec4f, model: array<vec4f, 3>) -> bool {
    return uses(USE_VOXELTREES) && stand_in.voxels != 0u && view < FIRST_LAMP_VIEW
        && voxel_pixel(stand_in, view, detail, model) >= stand_in.finest * largest_scale(model);
}

// True if the camera sees flat pictures of an object instead of its mesh, because it is this small.
// `stand_in` is the impostor in `StandIn`.
fn is_impostor(stand_in: u32, center: vec3f, radius: f32) -> bool {
    if !uses(USE_IMPOSTORS) || stand_in == 0u {
        return false;
    }
    // Every pixel of the pictures then covers at most one of the finished picture.
    let pixels = radius / length(center - frame.camera_position.xyz) / (2.0 * frame.slopes.w);
    return pixels < 0.5 * f32(IMPOSTOR_TILE);
}

// True if the camera sees the whole mesh of an object, and not its clusters. From this far away, a
// version with few triangles is exact enough, so clusters would only take more room and time.
// `error` is that of this version, see `MeshRange::simple_error`.
fn is_drawn_whole(error: f32, center: vec3f, radius: f32, scale: f32) -> bool {
    let distance = max(length(center - frame.camera_position.xyz) - radius, 0.0);
    return frame.savings.x <= 0.0 || error * scale <= frame.savings.x * distance;
}

// False if everything in the box around an object is behind what is drawn so far. `pyramid` is
// from occlusion.rs.
fn could_be_seen(
    pyramid: texture_2d<f32>, view_projection: mat4x4f, center: vec3f, radius: f32,
) -> bool {
    var low = vec2f(1.0);
    var high = vec2f(-1.0);
    var nearest = 0.0;
    for (var i = 0u; i < 8u; i++) {
        let side = vec3f(f32(i & 1u), f32((i >> 1u) & 1u), f32(i >> 2u)) * 2.0 - 1.0;
        let clip = view_projection * vec4f(center + side * radius, 1.0);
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

// The pictures of an impostor: how many there are in each direction, and how many pixels wide they
// are. Must match the constants in impostors.rs.
const IMPOSTOR_SIDES = 11u;
const IMPOSTOR_TILE = 48u;

// The direction that one of the pictures was taken from. Must match `direction` in impostors.rs.
fn impostor_direction(number: u32) -> vec3f {
    let p = vec2f(vec2u(number % IMPOSTOR_SIDES, number / IMPOSTOR_SIDES)) / f32(IMPOSTOR_SIDES - 1u) * 2.0 - 1.0;
    let y = 1.0 - abs(p.x) - abs(p.y);
    let fold = max(-y, 0.0);
    return normalize(vec3f(
        p.x - select(-fold, fold, p.x >= 0.0), y, p.y - select(-fold, fold, p.y >= 0.0)));
}

// Right and up in that picture. Must match `axes` in impostors.rs.
fn impostor_axes(direction: vec3f) -> mat2x3f {
    let up = select(vec3f(0.0, 1.0, 0.0), vec3f(0.0, 0.0, 1.0), abs(direction.y) > 0.99);
    let right = normalize(cross(up, direction));
    return mat2x3f(right, cross(direction, right));
}

fn world_position(uv: vec2f, depth: f32) -> vec3f {
    let clip = vec4f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    let world = frame.inverse_view_projection * clip;
    return world.xyz / world.w;
}

// How far a place in the picture is from where the film faces, at a distance of 1. `place` goes from -1 to
// 1, and up.
fn picture_slope(place: vec2f) -> vec2f {
    return place * frame.slopes.xy + vec2f(0.0, frame.previous_jitter.z);
}

// Which way the camera looks through a point of the picture, not normalized. `world_position` of a
// point close to the camera would lose most of its digits, a few kilometers from the middle of the
// world.
fn camera_direction(uv: vec2f) -> vec3f {
    if frame.previous_jitter.w > 0.0 {
        // Everything around the camera: once around from left to right, and from straight up to straight down.
        let around = (uv.x - 0.5) * 2.0 * PI;
        let up = (0.5 - uv.y) * PI;
        let along = vec3f(sin(around) * cos(up), sin(up), -cos(around) * cos(up));
        return (vec4f(along, 0.0) * frame.view).xyz;
    }
    let place = picture_slope(vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0));
    return (vec4f(place, -1.0, 0.0) * frame.view).xyz;
}

// How far something is from the camera, along the direction the camera faces.
fn view_distance(depth: f32) -> f32 {
    return frame.slopes.z / max(depth, 1e-9);
}

// Must match `CLUSTERS` in renderer.rs.
const CLUSTERS = vec3u(40u, 23u, 24u);
// The slices get thicker with distance. Everything further away is in the last one.
const CLUSTER_NEAR = 0.5;
const CLUSTER_FAR = 150.0;

// Where a slice starts.
fn cluster_distance(slice: u32) -> f32 {
    if slice == 0u {
        return 0.0;
    }
    if slice >= CLUSTERS.z {
        return 1.0e6;
    }
    return CLUSTER_NEAR * pow(CLUSTER_FAR / CLUSTER_NEAR, f32(slice - 1u) / f32(CLUSTERS.z - 2u));
}

// Which slice something at a distance is in.
fn cluster_slice(distance: f32) -> u32 {
    let steps = log(max(distance, 1e-3) / CLUSTER_NEAR) / log(CLUSTER_FAR / CLUSTER_NEAR);
    return u32(clamp(steps * f32(CLUSTERS.z - 2u) + 1.0, 0.0, f32(CLUSTERS.z - 1u)));
}

// For Many Lights: how many lamps are chosen for each of those blocks, and how many are remembered for
// each tile of 8 x 8 pixels. Must match many_lights.rs.
const CHOICES = 64u;
const LAMPS_PER_TILE = 16u;

fn lamp_tiles() -> vec2u {
    return (vec2u(frame.size.xy) + 7u) / 8u;
}

// How many numbers hold one bit for each lamp.
fn cluster_words() -> u32 {
    return max((frame.light_count + 31u) / 32u, 1u);
}

// How much of the light that the air spreads goes on nearly straight. 0 is all around.
const FORWARD = 0.76;

// Light that the air sends on from around the sun, from "Diffuse Radiation in the Galaxy" (Henyey
// and Greenstein, 1941).
fn haze(direction: vec3f) -> vec3f {
    let c = dot(direction, frame.sun_direction.xyz);
    let g2 = FORWARD * FORWARD;
    let d = 1.0 + g2 - 2.0 * FORWARD * c;
    return frame.sun_color.rgb * (frame.sun_color.w * (1.0 - g2) / (4.0 * PI * d * sqrt(d)));
}

// Without the haze, this must match `Sky::color` in scene.rs.
fn sky_colors(direction: vec3f) -> vec3f {
    return mix(frame.horizon.rgb, frame.zenith.rgb, sqrt(max(direction.y, 0.0)));
}

// The HDRI in a direction, blurred more at a higher level. Must match `direction` in environment.rs.
fn panorama(direction: vec3f, level: f32) -> vec3f {
    let around = atan2(direction.x, direction.z) - frame.map.y;
    let uv = vec2f(fract(0.5 - around / (2.0 * PI)), acos(clamp(direction.y, -1.0, 1.0)) / PI);
    return textureSampleLevel(environment, environment_sampler, uv, level).rgb * frame.map.z;
}

// Where a probe is: xyz: its cell, counted from the center of the world, w: its level
fn probe_cell(probe: u32) -> vec4i {
    let level = probe / PROBES_PER_LEVEL;
    let slot = vec3i(vec3u(probe, probe / 128u, probe / 16u) & vec3u(15u, 15u, 7u)).xzy;
    let first = vec3i(frame.probe_levels[level].xyz);
    return vec4i(first + ((slot - first) & (PROBE_COUNT - 1)), i32(level));
}

// What is seen behind the scene.
fn background(direction: vec3f) -> vec3f {
    if frame.map.x > 0.0 && frame.map.w == 0.0 {
        return sky_colors(direction);
    }
    return sky(direction);
}

// What a surface mirrors of the sky.
fn sky_reflection(direction: vec3f, roughness: f32) -> vec3f {
    if frame.map.x > 0.0 {
        return panorama(direction, roughness * 7.0);
    }
    return sky(direction);
}

fn sky(direction: vec3f) -> vec3f {
    if frame.map.x > 0.0 {
        return panorama(direction, 0.0);
    }
    let clear = mix(frame.horizon.rgb, frame.zenith.rgb, sqrt(max(direction.y, 0.0)));
    return clear + haze(direction);
}

// All light from the sky on a surface, if nothing is in the way.
fn sky_irradiance(normal: vec3f) -> vec3f {
    if frame.map.x > 0.0 {
        let s = sin(frame.map.y);
        let c = cos(frame.map.y);
        // As the panorama sees it, before it is turned.
        let n = vec3f(c * normal.x - s * normal.z, normal.y, s * normal.x + c * normal.z);
        let parts = array<f32, 9>(1.0, n.y, n.z, n.x, n.x * n.y, n.y * n.z,
            3.0 * n.z * n.z - 1.0, n.x * n.z, n.x * n.x - n.y * n.y);
        var sum = vec3f(0.0);
        for (var i = 0; i < 9; i++) {
            sum += frame.sky_irradiance[i].rgb * parts[i];
        }
        return max(sum, vec3f(0.0)) * frame.map.z;
    }
    let down = frame.sky_irradiance[0].rgb;
    let side = frame.sky_irradiance[1].rgb;
    let up = frame.sky_irradiance[2].rgb;
    let y = normal.y;
    let clear = side + (up - down) * 0.5 * y + ((up + down) * 0.5 - side) * y * y;
    // All light of `haze` on the surface: its first three spherical harmonics, each weakened as in
    // "An Efficient Representation for Irradiance Environment Maps" (Ramamoorthi and Hanrahan, 2001).
    let c = dot(normal, frame.sun_direction.xyz);
    let spread = 0.25 + 0.5 * FORWARD * c + 0.3125 * FORWARD * FORWARD * (1.5 * c * c - 0.5);
    return clear + frame.sun_color.rgb * (frame.sun_color.w * max(spread, 0.0));
}

// Hides distant things in the sky, so that the world has no visible edge.
fn fog(color: vec3f, direction: vec3f, distance: f32) -> vec3f {
    let amount = 1.0 - exp(-pow(distance * frame.horizon.w, 2.0));
    // Without the details of an HDRI.
    var far = background(direction);
    if frame.map.x > 0.0 && frame.map.w > 0.0 {
        far = panorama(direction, 6.0);
    }
    return mix(color, far, amount);
}

// How much light a meter takes away.
fn fog_density(height: f32) -> f32 {
    return frame.horizon.w * exp(-clamp(height * frame.air.x, -4.0, 60.0));
}

// The same for all the way to somewhere.
fn fog_depth(start: f32, end: f32, distance: f32) -> f32 {
    let rise = (end - start) * frame.air.x;
    var average = fog_density((start + end) * 0.5);
    if abs(rise) > 0.01 {
        average = abs(fog_density(start) - fog_density(end)) / abs(rise);
    }
    return average * distance;
}

// How much of a lamp's light arrives, reaching zero at its range.
fn falloff(distance: f32, range: f32) -> f32 {
    return lamp_window(distance, range) / max(distance * distance, 0.01);
}

fn lamp_window(distance: f32, range: f32) -> f32 {
    let window = saturate(1.0 - pow(distance / range, 4.0));
    return window * window;
}

// How much of its light a lamp sends in a direction, compared with straight ahead.
fn lamp_beam(light: Light, from_lamp: vec3f) -> f32 {
    if light.kind == SHINES_ALL_AROUND {
        return 1.0;
    }
    let cosine = dot(light.direction, from_lamp);
    if light.kind == SHINES_FROM_RECTANGLE {
        return max(cosine, 0.0);
    }
    let part = saturate(cosine * light.side.x + light.side.y);
    return part * part;
}

// The light of a lamp at a point in the air, `distance` away from its middle.
fn lamp_in_air(light: Light, position: vec3f, distance: f32) -> vec3f {
    var away = distance;
    if light.kind == SHINES_FROM_RECTANGLE {
        // Close to it, a rectangle isn't as bright as a point would be.
        away = sqrt(distance * distance + length(light.side) * light.half_height);
    }
    let from_lamp = normalize(position - light.position + light.direction * 1e-4);
    return light.color * (falloff(away, light.range) * lamp_beam(light, from_lamp));
}

// Whether a ball gets none of a lamp's light because it is beside or behind what the lamp shines on. Both
// are seen from the camera, and so is `direction`.
fn is_beside_lamp(light: Light, direction: vec3f, from_lamp: vec3f, radius: f32) -> bool {
    if light.kind == SHINES_ALL_AROUND {
        return false;
    }
    let ahead = dot(from_lamp, direction);
    if light.kind == SHINES_FROM_RECTANGLE {
        return ahead < -radius;
    }
    // From "Cull That Cone!" (Wronski, 2017).
    let cosine = light.side.z;
    let sine = sqrt(1.0 - cosine * cosine);
    let aside = sqrt(max(dot(from_lamp, from_lamp) - ahead * ahead, 0.0));
    return cosine * aside - ahead * sine > radius || ahead < -radius;
}

fn reflectance(surface: Surface) -> vec3f {
    return mix(vec3f(0.04 * (1.0 - surface.dull) * (1.0 + surface.shiny)), surface.color,
        surface.metallic);
}

// The same for light that only grazes it.
fn grazing_reflectance(surface: Surface) -> f32 {
    return mix(1.0 - surface.dull, 1.0, surface.metallic);
}

fn fresnel(surface: Surface, cosine: f32) -> vec3f {
    let f0 = reflectance(surface);
    return f0 + (grazing_reflectance(surface) - f0) * pow(saturate(1.0 - cosine), 5.0);
}

// Which way light goes on that gets through a surface. `bends` is how much stronger light bends in the
// thing than in air. 0 if all of it is mirrored back inside.
fn bent(direction: vec3f, normal: vec3f, bends: f32, inside: bool) -> vec3f {
    return refract(direction, normal, select(1.0 / bends, bends, inside));
}

// GGX, from "Microfacet Models for Refraction through Rough Surfaces" (Walter et al., 2007).
fn ggx(n_h: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let d = n_h * n_h * (a2 - 1.0) + 1.0;
    return a2 / (PI * d * d);
}

// Shadowing divided by 4 (n.l) (n.v), from "Understanding the Masking-Shadowing Function in
// Microfacet-Based BRDFs" (Heitz, 2014).
fn ggx_visibility(n_l: f32, n_v: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let l = n_v * sqrt(n_l * n_l * (1.0 - a2) + a2);
    let v = n_l * sqrt(n_v * n_v * (1.0 - a2) + a2);
    return 0.5 / max(l + v, 1e-6);
}

// Both for a brushed surface, whose highlights are longer one way. Directions are relative to it: x is
// along the brushed lines. From the same two papers.
fn brushed_ggx(h: vec3f, alpha: vec2f) -> f32 {
    let d = vec3f(h.xy / alpha, h.z);
    let square = dot(d, d);
    return 1.0 / (PI * alpha.x * alpha.y * square * square);
}

fn brushed_visibility(light: vec3f, view: vec3f, alpha: vec2f) -> f32 {
    let l = view.z * length(vec3f(alpha * light.xy, light.z));
    let v = light.z * length(vec3f(alpha * view.xy, view.z));
    return 0.5 / max(l + v, 1e-6);
}

// Along and across the brushed lines, as in "Revisiting Physically Based Shading at Imageworks" (Kulla
// and Conty, 2017).
fn brushed_alpha(surface: Surface) -> vec2f {
    let alpha = ggx_alpha(surface.roughness);
    return max(alpha * vec2f(1.0 + surface.stretch, 1.0 - surface.stretch), vec2f(0.002));
}

// The directions along and across the brushed lines, and out of the surface.
fn brushed_basis(surface: Surface) -> mat3x3f {
    let across = cross(surface.normal, surface.along);
    let size = length(across);
    if size < 1e-4 {
        return basis(surface.normal);
    }
    let y = across / size;
    return mat3x3f(cross(y, surface.normal), y, surface.normal);
}

// Cloth, from "Production Friendly Microfacet Sheen BRDF" (Estevez and Kulla, 2017), with the
// visibility of "Crafting a Next-Gen Material Pipeline for The Order: 1886" (Neubelt and Pettineo, 2013).
fn fuzz_light(roughness: f32, n_h: f32, n_l: f32, n_v: f32) -> f32 {
    let power = 1.0 / max(roughness, 0.1);
    let sine = sqrt(max(1.0 - n_h * n_h, 1e-6));
    return (2.0 + power) * pow(sine, power) / (2.0 * PI) / (4.0 * (n_l + n_v - n_l * n_v));
}

// How much of the light from all around that sends on. Fitted to the sum of `fuzz_light`.
fn fuzz_sum(roughness: f32, n_v: f32) -> f32 {
    let r = max(roughness, 0.1);
    let edge = 1.0 - n_v;
    let square = edge * edge;
    return saturate((0.181 - 0.018 * r) * r - 0.009 + (0.258 + 0.036 * r) * edge
        + (0.807 - 0.746 * r) * square * square);
}

// How much light clear varnish mirrors. The rest gets through it.
fn coat_fresnel(surface: Surface, cosine: f32) -> f32 {
    return surface.coat * (0.04 + 0.96 * pow(saturate(1.0 - cosine), 5.0));
}

fn ggx_alpha(roughness: f32) -> f32 {
    return max(roughness * roughness, 0.002);
}

// Where a point is on the images of its material.
struct Place {
    uv: vec2f,
    // How far `uv` moves in two directions, to pick an image of the right size.
    uv_x: vec2f,
    uv_y: vec2f,
    // How far the point moves in the same directions.
    x: vec3f,
    y: vec3f,
}

// Where a corner of a mesh is on the images of its material. `place` and `normal` are before the
// object's own transform. displacement.rs has the same in tiled_place.
fn image_place(object: Object, uv: vec2f, place: vec3f, normal: vec3f) -> vec2f {
    if (object.tiled & IS_TILED) == 0u {
        return uv;
    }
    let x = vec3f(object.model[0].x, object.model[1].x, object.model[2].x);
    let y = vec3f(object.model[0].y, object.model[1].y, object.model[2].y);
    let z = vec3f(object.model[0].z, object.model[1].z, object.model[2].z);
    // One image for each meter, upright on every side.
    let p = (place + 0.5) * vec3f(length(x), length(y), length(z));
    // Modelled meshes, and imported ones that have images but don't say where they go, say which
    // side of a box each face is most like, from 1 to 6.
    var facing = normal;
    if uv.x > 0.5 {
        let number = u32(uv.x + 0.5) - 1u;
        let way = select(1.0, -1.0, number % 2u == 1u);
        let axis = number / 2u;
        facing = vec3f(vec3u(axis) == vec3u(0u, 1u, 2u)) * way;
    }
    let side = abs(facing);
    if side.y > max(side.x, side.z) {
        return vec2f(p.x, p.z);
    }
    return select(vec2f(p.x * sign(facing.z), -p.y), vec2f(-p.z * sign(facing.x), -p.y), side.x > side.z);
}

// The direction of a surface with small bumps. Bumps are stored relative to the image, so this
// finds how the image lies on the surface, from "Followup: Normal Mapping Without Precomputed
// Tangents" (Schüler, 2013).
fn bumpy_normal(normal: vec3f, bump: vec2f, place: Place) -> vec3f {
    let lies = image_lies(normal, place);
    let right = lies[0];
    let down = lies[1];
    let size = max(dot(right, right), dot(down, down));
    if size <= 0.0 {
        return normal;
    }
    let b = bump * 2.0 - 1.0;
    let up = sqrt(max(1.0 - dot(b, b), 0.0));
    return normalize((right * b.x - down * b.y) / sqrt(size) + normal * up);
}

// The ways that an image goes to the right and down on a surface, longer where it is smaller.
fn image_lies(normal: vec3f, place: Place) -> mat2x3f {
    let across_x = cross(normal, place.x);
    let across_y = cross(place.y, normal);
    let side = select(-1.0, 1.0, dot(place.x, across_y) >= 0.0);
    let right = (across_y * place.uv_x.x + across_x * place.uv_y.x) * side;
    let down = (across_y * place.uv_x.y + across_x * place.uv_y.y) * side;
    return mat2x3f(right, down);
}

// The least alpha that is solid. 0 if nothing is cut out.
fn cutoff(material: Material) -> f32 {
    return f32((material.images.y >> 16u) & 0xffu) / 255.0;
}

fn translucency(material: Material) -> f32 {
    return f32(material.images.y >> 24u) / 255.0;
}

// In meters. Must match `FURTHEST` in subsurface.rs.
const FURTHEST_LIGHT = 0.02;

// `translucent` and `dull` as one number that is 0 or less, for the G-buffer. `dull` gets 16 steps.
// Light that gets around inside takes the place of what shines through, with 64 added.
fn pack_leaf(translucent: f32, dull: f32, scatter: f32) -> f32 {
    if scatter > 0.0 {
        let steps = clamp(round(sqrt(scatter / FURTHEST_LIGHT) * 16.0), 1.0, 16.0);
        return -(64.0 + 2.0 * round(dull * 15.0) + steps / 16.0);
    }
    return -(2.0 * round(dull * 15.0) + translucent);
}

// x: translucent, y: dull, z: scatter
fn unpack_leaf(packed: f32) -> vec3f {
    let scatters = packed <= -64.0;
    let rest = select(-packed, -packed - 64.0, scatters);
    let steps = floor(rest * 0.5);
    let part = rest - 2.0 * steps;
    return select(vec3f(part, steps / 15.0, 0.0),
        vec3f(0.0, steps / 15.0, part * part * FURTHEST_LIGHT), scatters);
}

// What only some materials have, in 64 bits. Nothing but zeros for all others. Clear varnish is what
// mirrors, so the G-buffer has its roughness in the usual place, and that of what is below it here.
fn pack_traits(surface: Surface) -> vec2u {
    if !surface.special {
        return vec2u(0u);
    }
    let axes = basis(surface.normal);
    if HAS_HAIR && surface.hair {
        // Here the way counts: what it mirrors is closer to the root. The roughness of varnish is never 0,
        // which tells both apart.
        let way = fract(atan2(dot(surface.along, axes[1]), dot(surface.along, axes[0])) / (2.0 * PI) + 1.0);
        return vec2u(
            u32(round(surface.occluded * 255.0)) | u32(round(surface.shiny * 15.0)) << 8u
                | u32(round(surface.messy * 63.0)) << 26u,
            (u32(round(way * 65536.0)) & 65535u) | u32(round(surface.backlit * 255.0)) << 16u | 1u << 31u);
    }
    // The other way along the lines is the same.
    let angle = fract(atan2(dot(surface.along, axes[1]), dot(surface.along, axes[0])) / PI + 1.0);
    let part = vec4u(round(vec4f(surface.shiny * 15.0, surface.coat * 63.0,
        max(surface.roughness * 255.0, 1.0), surface.stretch * 31.0 + 31.0)));
    let tint = vec3u(round(sqrt(saturate(surface.tint)) * 63.0));
    return vec2u(
        u32(round(surface.occluded * 255.0)) | part.x << 8u | part.y << 12u | part.z << 18u
            | part.w << 26u,
        tint.x | tint.y << 6u | tint.z << 12u | u32(round(surface.fuzz * 63.0)) << 18u
            | (u32(round(angle * 128.0)) & 127u) << 24u | 1u << 31u);
}

fn unpack_traits(packed: vec2u, plain: Surface) -> Surface {
    var surface = plain;
    if packed.y == 0u {
        return surface;
    }
    surface.special = true;
    surface.occluded = f32(packed.x & 255u) / 255.0;
    surface.shiny = f32(packed.x >> 8u & 15u) / 15.0;
    if HAS_HAIR && (packed.x >> 18u & 255u) == 0u {
        surface.hair = true;
        surface.messy = f32(packed.x >> 26u) / 63.0;
        surface.backlit = f32(packed.y >> 16u & 255u) / 255.0;
        let way = f32(packed.y & 65535u) / 65536.0 * 2.0 * PI;
        let axes = basis(surface.normal);
        surface.along = axes[0] * cos(way) + axes[1] * sin(way);
        surface.tint = vec3f(1.0);
        return surface;
    }
    surface.coat = f32(packed.x >> 12u & 63u) / 63.0;
    surface.stretch = f32(packed.x >> 26u) / 31.0 - 1.0;
    let tint = vec3f(vec3u(packed.y, packed.y >> 6u, packed.y >> 12u) & vec3u(63u)) / 63.0;
    surface.tint = tint * tint;
    surface.fuzz = f32(packed.y >> 18u & 63u) / 63.0;
    let angle = f32(packed.y >> 24u & 127u) / 128.0 * PI;
    let axes = basis(surface.normal);
    surface.along = axes[0] * cos(angle) + axes[1] * sin(angle);
    if surface.coat > 0.0 {
        surface.coat_roughness = surface.roughness;
        surface.roughness = f32(packed.x >> 18u & 255u) / 255.0;
    }
    return surface;
}

// The color of light that was inside.
fn inner_color(surface: Surface) -> vec3f {
    return surface.color * select(vec3f(1.0), surface.tint, surface.special && surface.fuzz <= 0.0);
}

// How rough what it mirrors looks from outside.
fn outer_roughness(surface: Surface) -> f32 {
    return select(surface.roughness, surface.coat_roughness, surface.coat > 0.0);
}

// The same where it is sharpest: across brushed lines.
fn sharpest_roughness(surface: Surface) -> f32 {
    return min(outer_roughness(surface), surface.roughness * sqrt(1.0 - abs(surface.stretch)));
}

// How far each color gets inside, for `profile`. Colors that a thing takes more of get less far.
fn scatter_shape(scatter: f32, color: vec3f) -> vec3f {
    let bright = color / max(max(color.r, max(color.g, color.b)), 1e-3);
    return scatter / 3.0 * max(bright * bright, vec3f(0.1));
}

// How much of the light that got inside comes out at a distance, for each square meter. From "Approximate
// Reflectance Profiles for Efficient Subsurface Scattering" (Christensen and Burley, 2015).
fn profile(shape: vec3f, distance: f32) -> vec3f {
    let part = exp(-distance / (3.0 * shape));
    return (part * part * part + part) / (8.0 * PI * shape * max(distance, 1e-6));
}

// How far away this part of all the light has come out.
fn distance_of(shape: f32, part: f32) -> f32 {
    let u = 1.0 - part;
    let g = 1.0 + 4.0 * u * (2.0 * u + sqrt(1.0 + 4.0 * u * u));
    let root = pow(g, 1.0 / 3.0);
    return 3.0 * shape * log((1.0 + 1.0 / root + root) / (4.0 * u));
}

struct Sent {
    // The part that isn't mirrored.
    matte: vec3f,
    glossy: vec3f,
}

// `brdf` for a surface with brushed lines, varnish or fuzz. The light comes from its own side.
fn special_brdf(surface: Surface, light: vec3f) -> Sent {
    let n_l = saturate(dot(surface.normal, light));
    let n_v = max(dot(surface.normal, surface.view), 1e-4);
    let half_way = normalize(light + surface.view);
    let n_h = saturate(dot(surface.normal, half_way));
    let v_h = saturate(dot(surface.view, half_way));
    let f = fresnel(surface, v_h);
    var glossy: vec3f;
    if surface.stretch == 0.0 {
        let alpha = ggx_alpha(surface.roughness);
        glossy = f * ggx(n_h, alpha) * ggx_visibility(n_l, n_v, alpha);
    } else {
        let axes = brushed_basis(surface);
        let alpha = brushed_alpha(surface);
        glossy = f * brushed_ggx(half_way * axes, alpha)
            * brushed_visibility(light * axes, vec3f((surface.view * axes).xy, n_v), alpha);
    }
    var matte = (1.0 - f) * (1.0 - surface.metallic) * surface.color / PI
        * (1.0 - surface.translucent);
    if surface.fuzz > 0.0 {
        let fuzz = surface.tint * fuzz_light(surface.roughness, n_h, n_l, n_v);
        let taken = max(surface.tint.r, max(surface.tint.g, surface.tint.b))
            * fuzz_sum(surface.roughness, n_v);
        glossy = mix(glossy, fuzz, surface.fuzz);
        matte *= 1.0 - surface.fuzz * taken;
    }
    if surface.coat > 0.0 {
        let alpha = ggx_alpha(surface.coat_roughness);
        let mirrored = coat_fresnel(surface, v_h);
        matte *= 1.0 - mirrored;
        glossy = glossy * (1.0 - mirrored)
            + mirrored * ggx(n_h, alpha) * ggx_visibility(n_l, n_v, alpha);
    }
    return Sent(matte * n_l, glossy * n_l);
}

// What strands of hair do with light, after "Light Scattering from Human Hair Fibers" (Marschner et al.,
// 2003), in the short form of "Physically Based Hair Shading in Unreal" (Karis, 2016): what each strand mirrors,
// what shines through it, and what is mirrored inside, which has its color. What gets around among many strands
// is added as if it were matte. `blur` is for light that comes from more than one place.
fn hair_light(surface: Surface, light: vec3f, backlit: f32, blur: f32) -> Sent {
    let along = surface.along;
    let view = surface.view;
    let sine_l = clamp(dot(along, light), -1.0, 1.0);
    let sine_v = clamp(dot(along, view), -1.0, 1.0);
    let cosine = max(cos(0.5 * abs(asin(sine_v) - asin(sine_l))), 0.05);
    let flat_l = light - sine_l * along;
    let flat_v = view - sine_v * along;
    let around = clamp(
        dot(flat_l, flat_v) / sqrt(dot(flat_l, flat_l) * dot(flat_v, flat_v) + 1e-6), -1.0, 1.0);
    let half_around = sqrt(saturate(0.5 + 0.5 * around));
    let color = clamp(surface.color, vec3f(1e-4), vec3f(1.0));
    let sum = sine_l + sine_v;
    let lobes = hair_lobes(surface, blur);

    // Mirrored by the outside.
    let mirror = hair_fresnel(sqrt(saturate(0.5 + 0.5 * dot(view, light))));
    let strength = 2.0 * (0.5 * (1.0 - surface.dull) * (1.0 + surface.shiny));
    var glossy = vec3f(hair_spread(sum, lobes[0]) * 0.25 * half_around * mirror * strength);
    // Straight through.
    let bends = 1.19 / cosine + 0.36 * cosine;
    let a = 1.0 / bends;
    let h = half_around * (1.0 + a * (0.6 - 0.8 * around));
    let enters = 1.0 - hair_fresnel(cosine * sqrt(saturate(1.0 - h * h)));
    let through = pow(color, vec3f(0.5 * sqrt(saturate(1.0 - h * h * a * a)) / cosine));
    glossy += hair_spread(sum, lobes[1]) * exp(-3.65 * around - 3.98) * enters * enters * through * backlit;
    // Mirrored by the inside of the far side.
    let inside = hair_fresnel(cosine * 0.5);
    glossy += hair_spread(sum, lobes[2]) * exp(17.0 * around - 16.78)
        * (1.0 - inside) * (1.0 - inside) * inside * pow(color, vec3f(0.8 / cosine));

    // As if the strands had a side that faces the camera.
    let side = flat_v / max(length(flat_v), 1e-4);
    let wrapped = saturate((dot(side, light) + 1.0) * 0.25);
    let matte = pow(color, vec3f(0.75)) * (wrapped * surface.messy / PI);
    return Sent(matte, glossy);
}

// For each of the three, how far along the strand it is moved, and how wide it is.
fn hair_lobes(surface: Surface, blur: f32) -> array<vec2f, 3> {
    let wide = blur + max(surface.roughness * surface.roughness, 0.02);
    return array(vec2f(-0.07, wide), vec2f(0.035, wide * 0.5 + blur * 0.5), vec2f(0.14, wide * 2.0));
}

fn hair_spread(sum: f32, lobe: vec2f) -> f32 {
    let away = (sum - lobe.x) / lobe.y;
    return exp(-0.5 * away * away) / (sqrt(2.0 * PI) * lobe.y);
}

fn hair_fresnel(cosine: f32) -> f32 {
    // Hair bends light 1.55 times as much as air.
    return 0.0465 + 0.9535 * pow(saturate(1.0 - cosine), 5.0);
}

// How much of even light from all around hair sends on. `blur` is as wide as such light needs.
fn hair_around(surface: Surface) -> Sent {
    let flat_v = surface.view - surface.along * dot(surface.along, surface.view);
    let side = flat_v / max(length(flat_v), 1e-4);
    let sent = hair_light(surface, side, 0.0, 0.2);
    return Sent(sent.matte * 2.0 * PI, sent.glossy * 2.0 * PI);
}

// Light can come out on any side of it.
fn lets_through(surface: Surface) -> bool {
    return surface.translucent > 0.0 || (HAS_HAIR && surface.hair);
}

// How much light from `light` a surface sends to the camera, including the cosine.
fn sent_on(surface: Surface, light: vec3f) -> Sent {
    if HAS_HAIR && surface.hair {
        return hair_light(surface, light, surface.backlit, 0.0);
    }
    let n_l = dot(surface.normal, light);
    if n_l <= 0.0 && surface.translucent <= 0.0 {
        return Sent();
    }
    let n_v = max(dot(surface.normal, surface.view), 1e-4);
    if n_l <= 0.0 {
        // From the other side, only what shines through.
        let through = (1.0 - fresnel(surface, n_v)) * (1.0 - surface.metallic);
        return Sent(through * inner_color(surface) * (surface.translucent * -n_l / PI), vec3f(0.0));
    }
    if HAS_TRAITS && surface.special {
        return special_brdf(surface, light);
    }
    let half_way = normalize(light + surface.view);
    let n_h = saturate(dot(surface.normal, half_way));
    let v_h = saturate(dot(surface.view, half_way));
    let alpha = ggx_alpha(surface.roughness);
    let f = fresnel(surface, v_h);
    let specular = f * ggx(n_h, alpha) * ggx_visibility(n_l, n_v, alpha);
    let diffuse = (1.0 - f) * (1.0 - surface.metallic) * surface.color / PI
        * (1.0 - surface.translucent);
    return Sent(diffuse * n_l, specular * n_l);
}

// What a lamp with a size is mirrored like: larger, as if the surface was rougher. After "Real Shading in
// Unreal Engine 4" (Karis, 2013).
fn facing_lamp(plain: Surface, light: Light, distance: f32) -> Surface {
    if light.size <= 0.0 {
        return plain;
    }
    var surface = plain;
    let wider = 0.33 * light.size / max(distance, light.size);
    surface.roughness = sqrt(saturate(ggx_alpha(plain.roughness) + wider));
    surface.coat_roughness = sqrt(saturate(ggx_alpha(plain.coat_roughness) + wider));
    return surface;
}

// The part of a path from `a` to `b`, around a ball, that light from there counts for, as seen from its
// middle. From "Real-Time Polygonal-Light Shading with Linearly Transformed Cosines" (Heitz et al., 2016),
// with the fit by Hill.
fn edge_light(a: vec3f, b: vec3f) -> vec3f {
    let x = dot(a, b);
    let y = abs(x);
    let v = (0.8543985 + (0.4965155 + 0.0145206 * y) * y) / (3.417594 + (4.1616724 + y) * y);
    let part = select(0.5 * inverseSqrt(max(1.0 - x * x, 1e-7)) - v, v, x > 0.0);
    return cross(a, b) * part;
}

// Which part of all matte light a level surface gets from a shape with these corners, without what is
// below the horizon. z is up.
fn light_above(corners: mat4x3f) -> f32 {
    var corner = corners;
    var sum = 0.0;
    // Where the edge of what is above goes down, and up again.
    var down = vec3f(0.0);
    var rise = vec3f(0.0);
    for (var i = 0u; i < 4u; i++) {
        var a = corner[i];
        var b = corner[(i + 1u) % 4u];
        if a.z <= 0.0 && b.z <= 0.0 {
            continue;
        }
        if a.z <= 0.0 {
            a += (b - a) * (a.z / (a.z - b.z));
            a = normalize(vec3f(a.xy, 0.0));
            rise = a;
        } else if b.z <= 0.0 {
            b = a + (b - a) * (a.z / (a.z - b.z));
            b = normalize(vec3f(b.xy, 0.0));
            down = b;
        }
        sum += edge_light(normalize(a), normalize(b)).z;
    }
    return max(sum + edge_light(down, rise).z, 0.0);
}

// How the bending in `from_rectangle` is corrected for rough surfaces. From left to right, the surface is seen from straight
// above to very flat, in equal steps of 1.5 radians, and from top to bottom it gets rougher, from 0 to 1. Made by
// docs/glossy-light.py.
//
// What they are of: x: the lower right corner, y: the upper right one, z: the middle, and w: the lower left one.
const GLOSSY_BENDS = array<vec4f, 64>(
    vec4f(1.0, 0.0, 1.0, 0.0), vec4f(1.0, -0.0001, 1.0, -0.0003), vec4f(1.0, -0.0001, 1.0, -0.0008), vec4f(1.0, -0.0005, 1.0, -0.0008),
    vec4f(0.9999, -0.0012, 1.0, -0.0005), vec4f(1.0, -0.0021, 1.0, -0.0008), vec4f(1.0001, -0.0047, 1.0, -0.0005), vec4f(0.9993, -0.021, 0.9996, -0.0001),
    vec4f(0.9998, -0.0001, 1.0, 0.0001), vec4f(0.9998, -0.0001, 1.0, -0.0043), vec4f(0.9997, -0.0012, 0.9998, -0.0077), vec4f(0.9996, -0.0041, 0.9997, -0.0098),
    vec4f(0.9993, -0.0101, 0.9993, -0.0101), vec4f(0.9985, -0.0216, 0.9987, -0.0086), vec4f(0.9952, -0.0477, 0.9968, -0.0058), vec4f(0.9091, -0.2388, 0.9468, 0.0645),
    vec4f(0.9969, 0.0, 1.0, 0.0001), vec4f(0.9966, -0.0008, 0.9995, -0.0166), vec4f(0.9955, -0.0053, 0.998, -0.03), vec4f(0.9929, -0.0169, 0.9948, -0.038),
    vec4f(0.9874, -0.0408, 0.9893, -0.0384), vec4f(0.9729, -0.0891, 0.9782, -0.0257), vec4f(0.9079, -0.2151, 0.9364, 0.043), vec4f(0.3505, -0.4367, 0.4114, 0.1559),
    vec4f(0.9808, -0.0002, 1.0, 0.0001), vec4f(0.9788, -0.0086, 0.9973, -0.0252), vec4f(0.9719, -0.0244, 0.9885, -0.0442), vec4f(0.9566, -0.0573, 0.9705, -0.047),
    vec4f(0.9228, -0.1202, 0.9368, -0.0219), vec4f(0.8415, -0.2317, 0.8663, 0.0465), vec4f(0.6195, -0.3874, 0.6668, 0.1413), vec4f(0.1285, -0.2863, 0.1196, 0.0075),
    vec4f(0.9314, -0.0001, 1.0, 0.0002), vec4f(0.9242, -0.0368, 0.9907, -0.0007), vec4f(0.9004, -0.0824, 0.9608, 0.006), vec4f(0.8527, -0.1466, 0.904, 0.03),
    vec4f(0.7662, -0.2341, 0.8072, 0.0727), vec4f(0.6136, -0.3355, 0.6433, 0.122), vec4f(0.362, -0.3884, 0.3688, 0.1243), vec4f(0.0605, -0.1829, 0.0399, -0.0521),
    vec4f(0.833, 0.0002, 1.0, -0.0004), vec4f(0.8197, -0.0728, 0.9818, 0.045), vec4f(0.7779, -0.1497, 0.9257, 0.0917), vec4f(0.7032, -0.2315, 0.8269, 0.1383),
    vec4f(0.5875, -0.3122, 0.678, 0.1795), vec4f(0.4229, -0.3678, 0.4713, 0.1953), vec4f(0.2155, -0.3396, 0.2197, 0.1465), vec4f(0.0295, -0.1257, 0.0181, -0.0253),
    vec4f(0.6993, 0.0004, 1.0, -0.0021), vec4f(0.6846, -0.0982, 0.9769, 0.087), vec4f(0.6395, -0.1937, 0.9066, 0.1704), vec4f(0.5617, -0.2802, 0.7861, 0.2418),
    vec4f(0.4479, -0.3454, 0.6136, 0.2918), vec4f(0.2996, -0.363, 0.3951, 0.2973), vec4f(0.1357, -0.2911, 0.1648, 0.2246), vec4f(0.0136, -0.0919, 0.012, 0.0462),
    vec4f(0.564, 0.0004, 1.0, -0.0022), vec4f(0.5521, -0.1063, 0.9769, 0.1202), vec4f(0.5147, -0.2068, 0.9055, 0.2351), vec4f(0.4488, -0.2925, 0.7809, 0.3362),
    vec4f(0.3511, -0.3464, 0.5999, 0.4055), vec4f(0.225, -0.342, 0.3731, 0.4124), vec4f(0.0933, -0.2501, 0.1466, 0.3181), vec4f(0.0071, -0.0702, 0.01, 0.1021),
);
// x: how much of the light is mirrored if all of it is, y: how much of that by what is only seen from the side.
const GLOSSY_SHARES = array<vec2f, 64>(
    vec2f(1.0, 0.0), vec2f(1.0, 0.0), vec2f(1.0, 0.0), vec2f(1.0001, 0.0003),
    vec2f(0.9998, 0.0049), vec2f(1.0, 0.0384), vec2f(1.0002, 0.1918), vec2f(0.9996, 0.6918),
    vec2f(0.9996, 0.0), vec2f(0.9996, 0.0), vec2f(0.9995, 0.0), vec2f(0.9994, 0.0004),
    vec2f(0.9994, 0.0052), vec2f(0.9988, 0.0389), vec2f(0.9965, 0.1891), vec2f(0.9559, 0.617),
    vec2f(0.9924, 0.0), vec2f(0.9922, 0.0), vec2f(0.9915, 0.0001), vec2f(0.99, 0.0007),
    vec2f(0.9866, 0.0065), vec2f(0.9783, 0.0391), vec2f(0.9493, 0.1569), vec2f(0.8889, 0.3682),
    vec2f(0.9564, 0.0), vec2f(0.9553, 0.0), vec2f(0.9517, 0.0002), vec2f(0.9444, 0.0013),
    vec2f(0.9301, 0.0074), vec2f(0.9043, 0.0316), vec2f(0.8678, 0.0958), vec2f(0.9112, 0.207),
    vec2f(0.8548, 0.0), vec2f(0.8526, 0.0001), vec2f(0.8458, 0.0003), vec2f(0.8338, 0.0015),
    vec2f(0.8176, 0.006), vec2f(0.8025, 0.0197), vec2f(0.8113, 0.0521), vec2f(0.9116, 0.1148),
    vec2f(0.6778, 0.0), vec2f(0.677, 0.0001), vec2f(0.6748, 0.0003), vec2f(0.6734, 0.0012),
    vec2f(0.6771, 0.0038), vec2f(0.6957, 0.011), vec2f(0.7486, 0.0283), vec2f(0.8868, 0.0675),
    vec2f(0.4758, 0.0), vec2f(0.4784, 0.0001), vec2f(0.4864, 0.0002), vec2f(0.5024, 0.0007),
    vec2f(0.5305, 0.0022), vec2f(0.5792, 0.006), vec2f(0.6667, 0.0159), vec2f(0.8522, 0.0427),
    vec2f(0.3069, 0.0), vec2f(0.3114, 0.0001), vec2f(0.3254, 0.0001), vec2f(0.3511, 0.0004),
    vec2f(0.3929, 0.0012), vec2f(0.46, 0.0034), vec2f(0.5737, 0.0093), vec2f(0.8069, 0.0281),
);

// What a surface sends to the camera of the light of a rectangle.
//
// Matte light is known exactly. For glossy light, all directions are bent so that what the surface mirrors
// turns into matte light. Others look up how in a large table. Here it follows from how a microfacet halfway between
// both directions tilts: the GGX distribution is itself matte light that was stretched by alpha, and `view *
// dot(mirrored, light) + light` is that half way, exactly around the mirrored direction. So a small table is
// enough for the rest, and smooth surfaces mirror straight edges.
fn from_rectangle(surface: Surface, light: Light) -> Sent {
    let to_light = light.position - surface.position;
    if dot(to_light, light.direction) >= -1e-4 {
        return Sent();
    }
    let width = length(light.side);
    let up = cross(light.side / width, light.direction) * light.half_height;
    let corners = mat4x3f(
        to_light - light.side - up,
        to_light + light.side - up,
        to_light + light.side + up,
        to_light - light.side + up,
    );
    // Its brightness, times PI.
    let bright = light.color * (PI / (4.0 * width * light.half_height));

    let normal = surface.normal;
    let cosine = dot(normal, surface.view);
    let level = surface.view - normal * cosine;
    let x = select(basis(normal)[0], level / max(length(level), 1e-6), dot(level, level) > 1e-8);
    let y = cross(normal, x);
    let seen = transpose(mat3x3f(x, y, normal)) * corners;
    let all = edge_light(normalize(seen[0]), normalize(seen[1]))
        + edge_light(normalize(seen[1]), normalize(seen[2]))
        + edge_light(normalize(seen[2]), normalize(seen[3]))
        + edge_light(normalize(seen[3]), normalize(seen[0]));
    let whole = length(all);
    let middle = mat3x3f(x, y, normal) * (all / max(whole, 1e-9));
    // The middle of what is above the surface can't be below it.
    let lit = normalize(middle + normal * max(0.05 - dot(middle, normal), 0.0));
    var sent: Sent;
    if surface.translucent > 0.0 || (HAS_HAIR && surface.hair) {
        sent.matte = sent_on(surface, middle).matte * bright * whole;
    } else {
        sent.matte = sent_on(surface, lit).matte / dot(lit, normal) * bright * light_above(seen);
    }
    if (HAS_HAIR && surface.hair) || (HAS_TRAITS && surface.special) {
        // As if it was round and as large. After "Real Shading in Unreal Engine 4" (Karis, 2013).
        var round_light = light;
        round_light.size = sqrt(4.0 * width * light.half_height / PI);
        // The place that is mirrored, or the closest one.
        let mirrored = reflect(-surface.view, normal);
        let ahead = -dot(to_light, light.direction);
        let toward = -dot(mirrored, light.direction);
        let way = mirrored * select(length(to_light), ahead / toward, toward > ahead / light.range) - to_light;
        let place = to_light + light.side * clamp(dot(way, light.side) / (width * width), -1.0, 1.0)
            + up * clamp(dot(way, up) / (light.half_height * light.half_height), -1.0, 1.0);
        let wide = facing_lamp(surface, round_light, length(place));
        sent.glossy = sent_on(wide, normalize(place)).glossy * bright * whole;
        return sent;
    }

    let n_v = clamp(cosine, 1e-3, 1.0);
    let alpha = ggx_alpha(surface.roughness);
    let place = vec2f(min(acos(n_v) / 1.5, 1.0), sqrt(alpha)) * 7.0;
    let first = min(vec2u(place), vec2u(6u));
    let part = place - vec2f(first);
    let at = first.y * 8u + first.x;
    let k = mix(mix(GLOSSY_BENDS[at], GLOSSY_BENDS[at + 1u], part.x),
        mix(GLOSSY_BENDS[at + 8u], GLOSSY_BENDS[at + 9u], part.x), part.y);
    let share = mix(mix(GLOSSY_SHARES[at], GLOSSY_SHARES[at + 1u], part.x),
        mix(GLOSSY_SHARES[at + 8u], GLOSSY_SHARES[at + 9u], part.x), part.y);
    let view = vec3f(sqrt(1.0 - n_v * n_v), 0.0, n_v);
    let mirrored = vec3f(-view.x, 0.0, n_v);
    var bent_corners: mat4x3f;
    for (var i = 0u; i < 4u; i++) {
        let corner = seen[i];
        let tilt = (view * dot(mirrored, corner) + corner) * vec3f(1.0, 1.0, alpha);
        bent_corners[i] = vec3f(tilt.x + k.y * tilt.z, k.z * tilt.y, k.w * tilt.x + k.x * tilt.z);
    }
    let f0 = reflectance(surface);
    sent.glossy = (f0 * share.x + (grazing_reflectance(surface) - f0) * share.y)
        * (bright / PI) * light_above(bent_corners);
    return sent;
}

// What a surface sends to the camera of a lamp's light, if nothing is in the way.
fn lit_by(surface: Surface, light: Light) -> Sent {
    let to_light = light.position - surface.position;
    let distance = length(to_light);
    if distance >= light.range {
        return Sent();
    }
    if light.kind == SHINES_FROM_RECTANGLE {
        var sent = from_rectangle(surface, light);
        let window = lamp_window(distance, light.range);
        sent.matte *= window;
        sent.glossy *= window;
        return sent;
    }
    let direction = to_light / distance;
    let beam = lamp_beam(light, -direction);
    if beam <= 0.0 {
        return Sent();
    }
    var sent = sent_on(facing_lamp(surface, light, distance), direction);
    let arriving = light.color * (falloff(distance, light.range) * beam);
    sent.matte *= arriving;
    sent.glossy *= arriving;
    return sent;
}

// The light that arrives from one place on a lamp, if all places on it were as bright.
fn light_from(light: Light, position: vec3f, place: vec3f) -> vec3f {
    let middle = light.position - position;
    let distance = length(middle);
    if light.kind == SHINES_FROM_RECTANGLE {
        let way = position - place;
        let far = dot(way, way);
        let cosine = dot(light.direction, way) / sqrt(max(far, 1e-9));
        return light.color * (max(cosine, 0.0) * lamp_window(distance, light.range) / max(far, 1e-3));
    }
    return light.color * (falloff(distance, light.range) * lamp_beam(light, -middle / distance));
}

// Somewhere on a lamp, as seen from `position`. `u` is random.
fn place_on_lamp(light: Light, position: vec3f, u: vec2f) -> vec3f {
    if light.kind == SHINES_FROM_RECTANGLE {
        let along = cross(light.direction, normalize(light.side)) * light.half_height;
        return light.position + light.side * (2.0 * u.x - 1.0) + along * (2.0 * u.y - 1.0);
    }
    if light.size <= 0.0 {
        return light.position;
    }
    let to_light = light.position - position;
    let distance = length(to_light);
    if distance <= light.size {
        return light.position;
    }
    let angle = u.x * 2.0 * PI;
    let around = vec2f(cos(angle), sin(angle)) * (sqrt(u.y) * light.size);
    return light.position + basis(to_light / distance) * vec3f(around, 0.0);
}

fn brdf(surface: Surface, light: vec3f) -> vec3f {
    let sent = sent_on(surface, light);
    return sent.matte + sent.glossy;
}

// The color that a surface gives to matte light, and to glossy light from all around. Dividing by
// them leaves light that changes slowly from pixel to pixel. Never zero.
fn matte_color(surface: Surface) -> vec3f {
    return max(surface.color * (1.0 - surface.metallic), vec3f(1e-3));
}

// Fitted by Karis in "Physically Based Shading on Mobile" (2014). What only some materials have is left
// out: whoever divides by it knows less than whoever multiplies.
fn glossy_color(plain: Surface) -> vec3f {
    var surface = plain;
    surface.roughness = outer_roughness(plain);
    surface.shiny = 0.0;
    let n_v = saturate(dot(surface.normal, surface.view));
    let r = surface.roughness * vec4f(-1.0, -0.0275, -0.572, 0.022) + vec4f(1.0, 0.0425, 1.04, -0.04);
    let a = min(r.x * r.x, exp2(-9.28 * n_v)) * r.x + r.y;
    let table = vec2f(-1.04, 1.04) * a + r.zw;
    return max(reflectance(surface) * table.x + grazing_reflectance(surface) * table.y,
        vec3f(1e-3));
}

// Stores a direction in two numbers, from "A Survey of Efficient Representations for
// Independent Unit Vectors" (Cigolle et al., 2014).
fn encode_direction(direction: vec3f) -> vec2f {
    let p = direction.xy / (abs(direction.x) + abs(direction.y) + abs(direction.z));
    let folded = (1.0 - abs(p.yx)) * select(vec2f(-1.0), vec2f(1.0), p >= vec2f(0.0));
    return select(folded, p, direction.z >= 0.0);
}

fn decode_direction(p: vec2f) -> vec3f {
    let z = 1.0 - abs(p.x) - abs(p.y);
    let folded = (1.0 - abs(p.yx)) * select(vec2f(-1.0), vec2f(1.0), p >= vec2f(0.0));
    return normalize(vec3f(select(folded, p, z >= 0.0), z));
}

// Two directions at a right angle to `n` and to each other, from "Building an Orthonormal
// Basis, Revisited" (Duff et al., 2017).
fn basis(n: vec3f) -> mat3x3f {
    let s = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    return mat3x3f(
        vec3f(1.0 + s * n.x * n.x * a, s * b, -s * n.x),
        vec3f(b, s + n.y * n.y * a, -n.y),
        n,
    );
}

// False for infinity and for what is no number. Compilers may drop `x != x`, so this looks at the bits.
fn is_finite(v: vec3f) -> bool {
    let exponent = vec3u(0x7f800000u);
    return all((bitcast<vec3u>(v) & exponent) != exponent);
}

// The PCG hash, from "Hash Functions for GPU Rendering" (Jarzynski and Olano, 2020).
var<private> random_state: u32;

fn seed_random(pixel: vec2u, number: u32) {
    random_state = pcg(pixel.x + pcg(pixel.y + pcg(number)));
}

fn pcg(value: u32) -> u32 {
    let state = value * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn pcg_all(values: vec4u) -> vec4u {
    let state = values * 747796405u + 2891336453u;
    let word = ((state >> ((state >> vec4u(28u)) + 4u)) ^ state) * 277803737u;
    return (word >> vec4u(22u)) ^ word;
}

fn random() -> f32 {
    random_state = pcg(random_state);
    return f32(random_state >> 8u) / 16777216.0;
}

fn random2() -> vec2f {
    let x = random();
    return vec2f(x, random());
}

// A direction around `normal`, more often where a matte surface receives more light.
fn cosine_direction(normal: vec3f, u: vec2f) -> vec3f {
    let angle = u.x * 2.0 * PI;
    let radius = sqrt(u.y);
    let local = vec3f(radius * cos(angle), radius * sin(angle), sqrt(1.0 - u.y));
    return normalize(basis(normal) * local);
}

// A small-scale normal that `view` can see, from "Sampling the GGX Distribution of Visible
// Normals" (Heitz, 2018). Both directions are relative to the surface.
fn visible_normal(view: vec3f, alpha: vec2f, u: vec2f) -> vec3f {
    let v = normalize(vec3f(alpha * view.xy, view.z));
    let length2 = dot(v.xy, v.xy);
    let t1 = select(vec3f(1.0, 0.0, 0.0), vec3f(-v.y, v.x, 0.0) / sqrt(length2), length2 > 0.0);
    let t2 = cross(v, t1);
    let r = sqrt(u.x);
    let angle = 2.0 * PI * u.y;
    let p1 = r * cos(angle);
    let s = 0.5 * (1.0 + v.z);
    let p2 = (1.0 - s) * sqrt(1.0 - p1 * p1) + s * r * sin(angle);
    let n = p1 * t1 + p2 * t2 + sqrt(max(0.0, 1.0 - p1 * p1 - p2 * p2)) * v;
    return normalize(vec3f(alpha * n.xy, max(0.0, n.z)));
}
