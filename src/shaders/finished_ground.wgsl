// Reads finished pieces of ground, instead of working out the material in every frame. Comes after
// gbuffer.wgsl. See finished_ground.rs, which has the same constants.

const GROUND_LEVELS = 6;
const GROUND_TILES = 8;
const GROUND_TILE = 128.0;
const GROUND_TEXEL = 0.015;
// Steeper ground would be stretched too much, seen from above.
const GROUND_STEEP = 0.6;

@group(1) @binding(0) var ground_colors: texture_2d_array<f32>;
// xy: the direction along x and z, z: roughness, w: as in `FragmentOutput`
@group(1) @binding(1) var ground_shapes: texture_2d_array<f32>;
// Which tile of the world each place holds.
@group(1) @binding(2) var<storage, read> ground_tiles: array<vec2i>;
@group(1) @binding(3) var ground_sampler: sampler;

struct FinishedGround {
    color: vec4f,
    shape: vec4f,
    is_known: bool,
}

fn finished_at(place: vec2f, level: i32) -> FinishedGround {
    let at = place / (GROUND_TEXEL * GROUND_TILE * exp2(f32(level)));
    let cell = vec2i(floor(at));
    let slot = cell & vec2i(GROUND_TILES - 1);
    var found = FinishedGround();
    if any(ground_tiles[(level * GROUND_TILES + slot.y) * GROUND_TILES + slot.x] != cell) {
        return found;
    }
    // Next to a tile is another one than in the world.
    let inside = clamp(fract(at) * GROUND_TILE, vec2f(0.5), vec2f(GROUND_TILE - 0.5));
    let pixel = vec2f(slot) * GROUND_TILE + inside;
    let uv = pixel / (GROUND_TILE * f32(GROUND_TILES));
    found.color = textureSampleLevel(ground_colors, ground_sampler, uv, level, 0.0);
    found.shape = textureSampleLevel(ground_shapes, ground_sampler, uv, level, 0.0);
    // That is no number that can be mixed.
    found.shape.w = textureLoad(ground_shapes, vec2i(pixel), level, 0).w;
    found.is_known = true;
    return found;
}

// `x` and `y`: how far the place moves within a pixel.
fn finished_ground(place: vec2f, x: vec2f, y: vec2f, pixel: vec2f) -> FinishedGround {
    let longer = dot(x, x) > dot(y, y);
    let long = select(y, x, longer);
    let short = length(select(x, y, longer));
    // Four places along the longer side.
    let wanted = log2(max(max(short, length(long) / 4.0), 1e-6) / GROUND_TEXEL);
    // Levels fade into each other by chance, which upscaling averages.
    var level = i32(floor(max(wanted, 0.0) + graph_dice_at(pixel).x));
    // The next one may be there already.
    for (var tries = 0; tries < 2 && level < GROUND_LEVELS; tries++) {
        var sum = finished_at(place, level);
        if sum.is_known {
            var color = vec4f(0.0);
            var shape = vec3f(0.0);
            var count = 0.0;
            for (var i = 0; i < 4; i++) {
                let found = finished_at(place + (f32(i) * 0.25 - 0.375) * long, level);
                if found.is_known {
                    color += found.color;
                    shape += found.shape.xyz;
                    count += 1.0;
                }
            }
            if count > 0.0 {
                sum.color = color / count;
                sum.shape = vec4f(shape / count, sum.shape.w);
            }
            return sum;
        }
        level++;
    }
    return FinishedGround();
}

@fragment
fn fs_ground(in: VertexOutput, @builtin(front_facing) front: bool) -> FragmentOutput {
    let place = place_of(in);
    if normalize(in.normal).y > GROUND_STEEP {
        let position = world_position(in.clip_position.xy * frame.size.zw, in.clip_position.z);
        let found = finished_ground(position.xz, place.x.xz, place.y.xz, in.clip_position.xy);
        if found.is_known {
            let flat = found.shape.xy;
            let normal = normalize(vec3f(flat.x, sqrt(max(1.0 - dot(flat, flat), 0.0)), flat.y));
            var out: FragmentOutput;
            out.color = found.color;
            out.normal = vec4f(encode_direction(normal), found.shape.zw);
            let now = in.now.xy / in.now.z - frame.jitter.xy;
            out.motion = (now - in.before.xy / in.before.z) * vec2f(0.5, -0.5);
            return out;
        }
    }
    return draw(in, front, place);
}
