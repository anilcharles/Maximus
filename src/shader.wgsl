struct Scene {
    view_projection: mat4x4f,
    camera_position: vec4f,
    // Direction towards the sun, normalized.
    sun_direction: vec4f,
    sky_color: vec4f,
}

@group(0) @binding(0) var<uniform> scene: Scene;

struct VertexInput {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) color: vec3f,
    @location(3) model_0: vec4f,
    @location(4) model_1: vec4f,
    @location(5) model_2: vec4f,
    @location(6) model_3: vec4f,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) world_position: vec3f,
    @location(1) normal: vec3f,
    @location(2) color: vec3f,
}

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    let model = mat4x4f(in.model_0, in.model_1, in.model_2, in.model_3);
    let world = model * vec4f(in.position, 1.0);
    var out: VertexOutput;
    out.clip_position = scene.view_projection * world;
    out.world_position = world.xyz;
    // Correct for rotation and uniform scaling.
    out.normal = (model * vec4f(in.normal, 0.0)).xyz;
    out.color = in.color;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4f {
    let normal = normalize(in.normal);
    let to_camera = scene.camera_position.xyz - in.world_position;
    let view = normalize(to_camera);
    let sun = scene.sun_direction.xyz;

    let diffuse = max(dot(normal, sun), 0.0);
    // Surfaces facing up receive more light from the sky.
    let ambient = mix(0.12, 0.35, normal.y * 0.5 + 0.5);
    let highlight = pow(max(dot(normal, normalize(sun + view)), 0.0), 48.0) * 0.25 * diffuse;
    let lit = in.color * (ambient + diffuse) + highlight;

    // Fade into the sky so the edge of the ground is hidden.
    let fog = 1.0 - exp(-pow(length(to_camera) * 0.025, 2.0));
    return vec4f(mix(lit, scene.sky_color.rgb, fog), 1.0);
}
