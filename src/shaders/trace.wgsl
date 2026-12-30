// Follows rays through the scene in software. See bvh.rs and tracing.rs.

// Must match `Node` in bvh.rs.
struct Node {
    low: vec3f,
    first: u32,
    high: vec3f,
    count: u32,
}

// Must match `InstanceData` in tracing.rs.
struct Instance {
    to_mesh: array<vec4f, 3>,
    color: vec3f,
    tree: u32,
}

struct Triangle {
    // w: 1 if its back looks like its front
    corner: vec4f,
    sides: array<vec4f, 2>,
}

@group(0) @binding(20) var<storage, read> nodes: array<Node>;
@group(0) @binding(21) var<storage, read> instances: array<Instance>;
@group(0) @binding(22) var<storage, read> mesh_nodes: array<Node>;
@group(0) @binding(23) var<storage, read> triangles: array<Triangle>;

const NO_TREE = 0xffffffffu;
// Must be more than `DEEPEST` in bvh.rs.
const STACK = 32u;
const MISSED = 1.0e30;

struct Hit {
    // `MISSED` if there was nothing.
    distance: f32,
    instance: u32,
    // In the space of the mesh. Not normalized.
    normal: vec3f,
    two_sided: bool,
}

// Where a ray enters a box, or `MISSED`.
fn enter(node_low: vec3f, node_high: vec3f, origin: vec3f, inverse: vec3f, nearest: f32) -> f32 {
    let a = (node_low - origin) * inverse;
    let b = (node_high - origin) * inverse;
    let near = min(a, b);
    let far = max(a, b);
    let start = max(max(near.x, near.y), max(near.z, 0.0));
    let end = min(min(far.x, far.y), min(far.z, nearest));
    return select(MISSED, start, start <= end);
}

// Dividing by it can't give something that is not a number.
fn inverse_of(direction: vec3f) -> vec3f {
    let tiny = select(vec3f(-1.0e-12), vec3f(1.0e-12), direction >= vec3f(0.0));
    return 1.0 / select(direction, tiny, abs(direction) < vec3f(1.0e-12));
}

// Looks for a closer hit in one mesh. The direction is not normalized, so distances stay those of
// the world.
fn trace_mesh(root: u32, origin: vec3f, direction: vec3f, any_hit: bool, hit: ptr<function, Hit>) -> bool {
    let inverse = inverse_of(direction);
    var stack: array<u32, STACK>;
    var height = 0u;
    var index = root;
    var found = false;
    loop {
        let node = mesh_nodes[index];
        if node.count > 0u {
            for (var i = node.first; i < node.first + node.count; i++) {
                // From "Fast, Minimum Storage Ray/Triangle Intersection" (Möller and Trumbore, 1997).
                let ab = triangles[i].sides[0].xyz;
                let ac = triangles[i].sides[1].xyz;
                let across = cross(direction, ac);
                let scale = 1.0 / dot(ab, across);
                let from_corner = origin - triangles[i].corner.xyz;
                let u = dot(from_corner, across) * scale;
                let turned = cross(from_corner, ab);
                let v = dot(direction, turned) * scale;
                let distance = dot(ac, turned) * scale;
                if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && distance > 0.0
                    && distance < (*hit).distance {
                    (*hit).distance = distance;
                    (*hit).normal = cross(ab, ac);
                    (*hit).two_sided = triangles[i].corner.w > 0.0;
                    found = true;
                    if any_hit {
                        return true;
                    }
                }
            }
        } else {
            let a = mesh_nodes[node.first];
            let b = mesh_nodes[node.first + 1u];
            let to_a = enter(a.low, a.high, origin, inverse, (*hit).distance);
            let to_b = enter(b.low, b.high, origin, inverse, (*hit).distance);
            let a_first = to_a <= to_b;
            let far = max(to_a, to_b);
            if min(to_a, to_b) < MISSED {
                if far < MISSED {
                    stack[height] = select(node.first, node.first + 1u, a_first);
                    height++;
                }
                index = select(node.first + 1u, node.first, a_first);
                continue;
            }
        }
        if height == 0u {
            return found;
        }
        height--;
        index = stack[height];
    }
    return found;
}

// The first thing that a ray hits within `reach`, or with `any_hit` whether there is something.
fn trace(origin: vec3f, direction: vec3f, reach: f32, any_hit: bool) -> Hit {
    var hit = Hit(reach, 0u, vec3f(0.0), false);
    var found = false;
    let inverse = inverse_of(direction);
    var stack: array<u32, STACK>;
    var height = 0u;
    var index = 0u;
    loop {
        let node = nodes[index];
        if node.count > 0u {
            for (var i = node.first; i < node.first + node.count; i++) {
                let tree = instances[i].tree;
                if tree == NO_TREE {
                    continue;
                }
                let rows = instances[i].to_mesh;
                let start = transform_point(rows, origin);
                let along = vec3f(
                    dot(rows[0].xyz, direction), dot(rows[1].xyz, direction), dot(rows[2].xyz, direction));
                if trace_mesh(tree, start, along, any_hit, &hit) {
                    hit.instance = i;
                    found = true;
                    if any_hit {
                        return hit;
                    }
                }
            }
        } else if node.first > 0u {
            let a = nodes[node.first];
            let b = nodes[node.first + 1u];
            let to_a = enter(a.low, a.high, origin, inverse, hit.distance);
            let to_b = enter(b.low, b.high, origin, inverse, hit.distance);
            let a_first = to_a <= to_b;
            let far = max(to_a, to_b);
            if min(to_a, to_b) < MISSED {
                if far < MISSED {
                    stack[height] = select(node.first, node.first + 1u, a_first);
                    height++;
                }
                index = select(node.first + 1u, node.first, a_first);
                continue;
            }
        }
        if height == 0u {
            break;
        }
        height--;
        index = stack[height];
    }
    if !found {
        hit.distance = MISSED;
    }
    return hit;
}

// The direction that the surface of a hit faces in the world, before turning it to the viewer.
fn hit_normal(hit: Hit) -> vec3f {
    let rows = instances[hit.instance].to_mesh;
    return normalize(
        rows[0].xyz * hit.normal.x + rows[1].xyz * hit.normal.y + rows[2].xyz * hit.normal.z);
}
