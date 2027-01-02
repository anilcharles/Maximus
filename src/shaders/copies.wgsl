// For shaders that draw meshes as copies of their parts. They need `visible` of cull.wgsl.

// See `IS_COPY` in common.wgsl.
// The last one says how long the lists of a view in `visible` are.
@group(0) @binding(13) var<storage, read> copies: array<vec4f>;

// What an instance is: an object, and which copy of a part of it. That is 0 for all of it.
struct Drawn {
    object: u32,
    copy: u32,
}

// `view` is the one that is drawn.
fn drawn(instance: u32, view: u32) -> Drawn {
    if (instance & IS_COPY) == 0u {
        return Drawn(visible[instance], 0u);
    }
    let entry = bitcast<vec4u>(copies[(instance >> COPY_ENTRY_SHIFT) & COPY_ENTRIES]);
    let number = instance & ((1u << COPY_ENTRY_SHIFT) - 1u);
    // Views that nothing is drawn for have no lists, and those of `LATE_VIEW` are the last ones.
    let length = bitcast<u32>(copies[arrayLength(&copies) - 1u].x);
    let first = select(view * length, arrayLength(&visible) - length, view == LATE_VIEW);
    let list = first + entry.x;
    return Drawn(visible[list + number / entry.z], entry.y + number % entry.z * 3u);
}

// From the space of a part to the space of its object.
fn copied(position: vec3f, copy: u32) -> vec3f {
    if copy == 0u {
        return position;
    }
    let place = vec4f(position, 1.0);
    return vec3f(dot(copies[copy], place), dot(copies[copy + 1u], place), dot(copies[copy + 2u], place));
}

// The same for a direction. Parts are never stretched.
fn copied_normal(normal: vec3f, copy: u32) -> vec3f {
    if copy == 0u {
        return normal;
    }
    return normalize(vec3f(
        dot(copies[copy].xyz, normal), dot(copies[copy + 1u].xyz, normal),
        dot(copies[copy + 2u].xyz, normal)));
}
