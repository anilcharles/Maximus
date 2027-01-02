//! The sun's shadow: cascaded shadow maps. Also what draws anything's shadow.
//!
//! The scene is drawn as the sun sees it, once for each of four distances from the camera. The
//! closest part covers a small area in detail, and the furthest a large area roughly.

use glam::{IVec2, IVec3, Mat4, Vec3, Vec4, camera::rh};
use wgpu::TextureUsages as Usage;

use crate::{
    camera::Camera, gfx, materials::Graphs, mesh::Vertex, profiler::Profiler,
    scene_data::SceneData, visibility::Visibility, voxels::VoxelTrees,
};

/// Must match `CASCADES` in common.wgsl.
pub const CASCADES: usize = 4;
/// These are drawn in every frame. The others take turns, see `FarShadows` in renderer.rs.
pub const NEAR_PARTS: usize = 2;
const NAMES: [&str; CASCADES] = ["shadow 1", "shadow 2", "shadow 3", "shadow 4"];
/// The width and height of each part, in texels.
pub const SIZE: u32 = 2048;
/// Nothing further than this from the camera is in shadow.
const DISTANCE: f32 = 120.0;
/// How far towards the sun something can be and still cast a shadow into view.
const REACH: f32 = 200.0;
/// The depths of a part only change when the camera gets this much closer to the sun, in meters.
/// Until then, what was drawn can be used again.
const DEPTH_STEP: f32 = 32.0;
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The view from the sun for one part.
#[derive(Clone, Copy, PartialEq)]
pub struct Cascade {
    pub view: Mat4,
    /// The size of its texels in the world.
    pub texel: f32,
    /// How the sun turns the world.
    from_sun: Mat4,
    /// Its middle as the sun sees it, in texels, and in steps of `DEPTH_STEP`.
    place: IVec3,
}

impl Cascade {
    /// Where what this part shows was in the texture of `known`, in texels from where it is now. `None`
    /// if that is of no use.
    pub fn moved_from(&self, known: &Self) -> Option<IVec2> {
        let moved = self.place - known.place;
        let fits = self.texel == known.texel && self.from_sun == known.from_sun && moved.z == 0;
        // Rows count downwards.
        let moved = IVec2::new(moved.x, -moved.y);
        (fits && moved.abs().max_element() < SIZE as i32 / 2).then_some(moved)
    }
}

/// The corners of what stays in a part that moved, from -1 to 1: the lowest, then the highest. Whatever
/// is completely in there is drawn already.
pub fn kept(moved: Option<IVec2>) -> Vec4 {
    let Some(moved) = moved else {
        return Vec4::new(1.0, 1.0, -1.0, -1.0);
    };
    let size = SIZE as i32;
    // A texel less at each side.
    let low = (-moved).max(IVec2::ZERO) + 1;
    let high = (size - moved).min(IVec2::splat(size)) - 1;
    let [low, high] = [low, high].map(|texels| texels.as_vec2() * 2.0 / SIZE as f32 - 1.0);
    Vec4::new(low.x, -high.y, high.x, -low.y)
}

/// Where each part ends. A mix of even steps and steps that keep multiplying, from
/// "Parallel-Split Shadow Maps for Large-scale Virtual Environments" (Zhang et al., 2006).
fn split(index: usize) -> f32 {
    let part = index as f32 / CASCADES as f32;
    let even = 1.0 + (DISTANCE - 1.0) * part;
    let growing = DISTANCE.powf(part);
    even + (growing - even) * 0.8
}

/// The view from the sun for each part.
pub fn cascades(camera: &Camera, aspect: f32, sun: Vec3) -> [Cascade; CASCADES] {
    let up = if sun.y.abs() > 0.99 { Vec3::X } else { Vec3::Y };
    let from_sun = rh::view::look_to_mat4(Vec3::ZERO, -sun, up);
    let mut near = 0.0;
    std::array::from_fn(|index| {
        let far = split(index + 1);
        // The smallest ball around what the camera sees between the two distances. A ball stays
        // the same size when the camera turns, so the edges of shadows don't shimmer.
        let slope = camera.corner_slope(aspect);
        let along = ((far + near) * 0.5 * (1.0 + slope * slope)).min(far);
        let radius = (far - along).hypot(far * slope);
        let radius = (radius * 16.0).ceil() / 16.0;
        near = far;
        let center = from_sun.transform_point3(camera.position + camera.film() * along);
        // Move in whole texels, for the same reason.
        let texel = radius * 2.0 / SIZE as f32;
        let steps = (center / Vec3::new(texel, texel, DEPTH_STEP)).round();
        let (x, y) = (steps.x * texel, steps.y * texel);
        let z = steps.z * DEPTH_STEP;
        let projection = rh::proj::directx::orthographic(
            x - radius,
            x + radius,
            y - radius,
            y + radius,
            -z - radius - REACH - DEPTH_STEP * 0.5,
            -z + radius + DEPTH_STEP * 0.5,
        );
        Cascade {
            view: projection * from_sun,
            texel,
            from_sun,
            place: steps.as_ivec3(),
        }
    })
}

/// True if the camera moved so little that a distant part from before still covers what it sees.
pub fn is_near(before: &Camera, now: &Camera) -> bool {
    before.position.distance(now.position) < 0.5
        && before.film().dot(now.film()) > 0.9995
        && before.corner_slope(1.0) == now.corner_slope(1.0)
}

/// Draws how far things are from a light, in one view.
pub struct Caster {
    pipeline: wgpu::RenderPipeline,
    /// For meshes with holes.
    cutout_pipeline: wgpu::RenderPipeline,
}

/// What a `Caster` needs for one view: for solid meshes, and for those with holes.
pub struct Bindings([wgpu::BindGroup; 2]);

/// What draws first, over the whole view.
type Start<'a> = (&'a wgpu::RenderPipeline, &'a wgpu::BindGroup);

impl Caster {
    fn new(device: &wgpu::Device, graphs: &Graphs) -> Self {
        Self {
            pipeline: create_pipeline(device, false, graphs, false),
            cutout_pipeline: create_pipeline(device, true, graphs, false),
        }
    }

    pub fn bind(
        &self,
        device: &wgpu::Device,
        frame_buffer: &wgpu::Buffer,
        data: &SceneData,
        visibility: &Visibility,
        view: usize,
    ) -> Bindings {
        let solid = [
            (0, frame_buffer.as_entire_binding()),
            (1, data.objects.as_entire_binding()),
            (2, visibility.visible()),
            (13, visibility.copies()),
            (3, visibility.view(view)),
        ];
        let mut cutout = solid.to_vec();
        cutout.extend([
            (4, data.materials.as_entire_binding()),
            (5, data.uvs.as_entire_binding()),
            (9, data.parameters.as_entire_binding()),
        ]);
        cutout.extend(data.image_bindings([6, 8, 7]));
        Bindings([
            gfx::bind(device, &self.pipeline.get_bind_group_layout(0), &solid),
            gfx::bind(
                device,
                &self.cutout_pipeline.get_bind_group_layout(0),
                &cutout,
            ),
        ])
    }

    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        name: &str,
        (output, start): (&wgpu::TextureView, Option<Start>),
        bindings: &Bindings,
        (data, visibility, view, voxels): (&SceneData, &Visibility, usize, Option<&VoxelTrees>),
        timestamp_writes: Option<wgpu::RenderPassTimestampWrites>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(name),
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: output,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes,
            ..Default::default()
        });
        if let Some((pipeline, known)) = start {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, known, &[]);
            pass.draw(0..3, 0..1);
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bindings.0[0], &[]);
        visibility.draw(&mut pass, data, view, |batch| !batch.cutout);
        pass.set_pipeline(&self.cutout_pipeline);
        pass.set_bind_group(0, &bindings.0[1], &[]);
        visibility.draw(&mut pass, data, view, |batch| batch.cutout);
        if let Some(voxels) = voxels {
            voxels.draw_shadow(&mut pass, view - 1);
        }
    }
}

/// A square shadow map with `count` layers: the texture, all of them for shaders to read, and each by
/// itself, to draw to.
pub fn layers(
    device: &wgpu::Device,
    label: &str,
    size: u32,
    count: usize,
) -> (wgpu::Texture, wgpu::TextureView, Vec<wgpu::TextureView>) {
    let usage = Usage::TEXTURE_BINDING | Usage::COPY_DST;
    let texture = create_texture(device, label, size, count as u32, usage);
    let parts = (0..count as u32)
        .map(|layer| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: layer,
                array_layer_count: Some(1),
                ..Default::default()
            })
        })
        .collect();
    let map = texture.create_view(&Default::default());
    (texture, map, parts)
}

pub struct Shadows {
    /// All parts, for the lighting to read.
    pub map: wgpu::TextureView,
    parts: Vec<wgpu::TextureView>,
    pub caster: Caster,
    bindings: [Bindings; CASCADES],
    /// Tells how much of a small area is closer to the light than a point.
    pub sampler: wgpu::Sampler,
    texture: wgpu::Texture,
    /// Made when a part moves for the first time.
    mover: Option<Mover>,
}

/// Draws a part with what it already had.
struct Mover {
    pipeline: wgpu::RenderPipeline,
    /// A part can't be read and drawn at the same time, so it is drawn here.
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    /// How far each part moved.
    moved: [wgpu::Buffer; CASCADES],
    bindings: [wgpu::BindGroup; CASCADES],
}

impl Mover {
    fn new(device: &wgpu::Device, parts: &[wgpu::TextureView]) -> Self {
        let module = gfx::shader(
            device,
            "move shadows",
            include_str!("shaders/shadow_move.wgsl"),
        );
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("move shadows"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            multiview_mask: None,
            cache: None,
        });
        let texture = create_texture(device, "moved shadows", SIZE, 1, Usage::COPY_SRC);
        let usage = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        let moved =
            std::array::from_fn(|_| gfx::buffer(device, "shadows moved", &[0i32; 4], usage));
        let layout = pipeline.get_bind_group_layout(0);
        let bindings = std::array::from_fn(|index: usize| {
            let resources = [
                (1, gfx::view(&parts[index])),
                (2, moved[index].as_entire_binding()),
            ];
            gfx::bind(device, &layout, &resources)
        });
        Self {
            pipeline,
            view: texture.create_view(&Default::default()),
            texture,
            moved,
            bindings,
        }
    }
}

fn create_texture(
    device: &wgpu::Device,
    label: &str,
    size: u32,
    parts: u32,
    usage: Usage,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: parts,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: usage | Usage::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

impl Shadows {
    /// `size` is `SIZE`, or 1 if there will never be shadows.
    pub fn new(
        device: &wgpu::Device,
        frame_buffer: &wgpu::Buffer,
        data: &SceneData,
        visibility: &Visibility,
        graphs: &Graphs,
        size: u32,
    ) -> Self {
        let (texture, map, parts) = layers(device, "shadows", size, CASCADES);
        let caster = Caster::new(device, graphs);
        Self {
            map,
            parts,
            bindings: bind(device, &caster, frame_buffer, data, visibility),
            caster,
            sampler: gfx::shadow_sampler(device, "shadows"),
            texture,
            mover: None,
        }
    }

    /// Call when the scene has other graphs, or images are cut into tiles or not any more, before
    /// `objects_replaced`.
    pub fn graphs_replaced(&mut self, device: &wgpu::Device, graphs: &Graphs, tiles: bool) {
        self.caster.cutout_pipeline = create_pipeline(device, true, graphs, tiles);
    }

    /// Call when `data` and `visibility` have new buffers.
    pub fn objects_replaced(
        &mut self,
        device: &wgpu::Device,
        frame_buffer: &wgpu::Buffer,
        data: &SceneData,
        visibility: &Visibility,
    ) {
        self.bindings = bind(device, &self.caster, frame_buffer, data, visibility);
    }

    /// Draws some of the parts. Those that only moved keep what they have, see `Cascade::moved_from`.
    pub fn draw(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        (data, visibility, voxels): (&SceneData, &Visibility, Option<&VoxelTrees>),
        drawn: [bool; CASCADES],
        moved: [Option<IVec2>; CASCADES],
        profiler: &mut Option<&mut Profiler>,
    ) {
        for (index, name) in NAMES.into_iter().enumerate() {
            if !drawn[index] {
                continue;
            }
            let timer = profiler.as_mut().map(|profiler| profiler.render(name));
            let mover = moved[index].map(|moved| {
                let mover = (self.mover).get_or_insert_with(|| Mover::new(device, &self.parts));
                let moved = [moved.x, moved.y, 0, 0];
                queue.write_buffer(&mover.moved[index], 0, bytemuck::cast_slice(&moved));
                &*mover
            });
            self.caster.draw(
                encoder,
                name,
                (
                    mover.map_or(&self.parts[index], |mover| &mover.view),
                    mover.map(|mover| (&mover.pipeline, &mover.bindings[index])),
                ),
                &self.bindings[index],
                (data, visibility, index + 1, voxels),
                timer,
            );
            if let Some(mover) = mover {
                let mut part = self.texture.as_image_copy();
                part.origin.z = index as u32;
                let size = wgpu::Extent3d {
                    depth_or_array_layers: 1,
                    ..self.texture.size()
                };
                encoder.copy_texture_to_texture(mover.texture.as_image_copy(), part, size);
            }
        }
    }
}

fn bind(
    device: &wgpu::Device,
    caster: &Caster,
    frame_buffer: &wgpu::Buffer,
    data: &SceneData,
    visibility: &Visibility,
) -> [Bindings; CASCADES] {
    std::array::from_fn(|index| caster.bind(device, frame_buffer, data, visibility, index + 1))
}

/// How the vertices of meshes are read.
pub fn vertices() -> wgpu::VertexBufferLayout<'static> {
    const ATTRIBUTES: [wgpu::VertexAttribute; 2] =
        wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
    wgpu::VertexBufferLayout {
        array_stride: size_of::<Vertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &ATTRIBUTES,
    }
}

fn create_pipeline(
    device: &wgpu::Device,
    cutout: bool,
    graphs: &Graphs,
    tiles: bool,
) -> wgpu::RenderPipeline {
    let source = include_str!("shaders/shadow.wgsl");
    let module = gfx::material_shader(device, "shadow", graphs, source, tiles);
    match cutout {
        true => mesh_pipeline(device, "shadow", &module, "vs_cutout", Some("fs_cutout")),
        false => mesh_pipeline(device, "shadow", &module, "vs_main", None),
    }
}

/// Draws how far the surfaces of meshes are. Without `fragment`, they have no holes.
pub fn mesh_pipeline(
    device: &wgpu::Device,
    label: &str,
    module: &wgpu::ShaderModule,
    vertex: &str,
    fragment: Option<&str>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: None,
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers: &[Some(vertices())],
        },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            // Without this, sloped surfaces would cast shadows on themselves.
            bias: wgpu::DepthBiasState {
                constant: 0,
                slope_scale: 1.5,
                clamp: 0.0,
            },
        }),
        multisample: Default::default(),
        fragment: fragment.map(|entry| wgpu::FragmentState {
            module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[],
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_holds_what_the_camera_sees_there() {
        let camera = Camera::new(Vec3::new(5.0, 2.0, -3.0), Vec3::new(9.0, 1.0, 4.0));
        let views = cascades(&camera, 16.0 / 9.0, Vec3::new(0.5, 0.8, 0.3).normalize());
        let mut near = 0.0;
        for (index, Cascade { view, .. }) in views.into_iter().enumerate() {
            let far = split(index + 1);
            for distance in [near, (near + far) / 2.0, far] {
                let point = camera.position + camera.forward() * distance;
                let place = view.project_point3(point);
                assert!(place.x.abs() <= 1.0 && place.y.abs() <= 1.0);
                assert!((0.0..=1.0).contains(&place.z));
            }
            near = far;
        }
        assert_eq!(split(CASCADES), DISTANCE);
    }

    #[test]
    fn what_a_part_shows_moves_in_whole_texels() {
        let sun = Vec3::new(0.5, 0.8, 0.3).normalize();
        let to = Vec3::new(9.0, 1.0, 4.0);
        let at = |from: Vec3| cascades(&Camera::new(from, from + to), 16.0 / 9.0, sun);
        let before = at(Vec3::new(5.0, 2.0, -3.0));
        // Sideways to the sun, so that the depths stay.
        let now =
            at(Vec3::new(5.0, 2.0, -3.0) + sun.cross(Vec3::Y) * 0.9 + sun.cross(Vec3::X) * 0.4);
        for (before, now) in before.iter().zip(&now) {
            let moved = now.moved_from(before).expect("it is close");
            let point = Vec3::new(6.0, 1.0, -2.0);
            let texels = |view: Mat4| {
                let place = view.project_point3(point);
                let place = glam::Vec2::new(place.x, -place.y) * 0.5 + 0.5;
                (place * SIZE as f32, view.project_point3(point).z)
            };
            let ((old, old_depth), (new, depth)) = (texels(before.view), texels(now.view));
            assert!(
                (old - new - moved.as_vec2()).length() < 0.05,
                "{old} {new} {moved}"
            );
            assert!((old_depth - depth).abs() < 1e-5);
            // The corners of what stays were in the picture before, and no more than a texel is lost.
            let kept = kept(Some(moved));
            let corners = [(kept.x, -kept.w), (kept.z, -kept.y)];
            for (x, y) in corners {
                let texel = (glam::Vec2::new(x, y) * 0.5 + 0.5) * SIZE as f32;
                let old = texel + moved.as_vec2();
                assert!(old.min_element() > 0.9 && old.max_element() < SIZE as f32 - 0.9);
                assert!(texel.min_element() > 0.9 && texel.max_element() < SIZE as f32 - 0.9);
            }
        }
        // Another sun, or too far away.
        let other = cascades(&Camera::new(to, to * 2.0), 16.0 / 9.0, Vec3::Y);
        assert_eq!(other[0].moved_from(&before[0]), None);
        assert_eq!(at(Vec3::splat(900.0))[0].moved_from(&before[0]), None);
    }
}
