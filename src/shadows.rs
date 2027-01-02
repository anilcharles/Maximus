//! The sun's shadow: cascaded shadow maps. Also what draws anything's shadow.
//!
//! The scene is drawn as the sun sees it, once for each of four distances from the camera. The
//! closest part covers a small area in detail, and the furthest a large area roughly.

use glam::{Mat4, Vec3, camera::rh};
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
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Where each part ends. A mix of even steps and steps that keep multiplying, from
/// "Parallel-Split Shadow Maps for Large-scale Virtual Environments" (Zhang et al., 2006).
fn split(index: usize) -> f32 {
    let part = index as f32 / CASCADES as f32;
    let even = 1.0 + (DISTANCE - 1.0) * part;
    let growing = DISTANCE.powf(part);
    even + (growing - even) * 0.8
}

/// The view from the sun for each part.
///
/// Each comes with the size of its texels in the world.
pub fn cascades(camera: &Camera, aspect: f32, sun: Vec3) -> [(Mat4, f32); CASCADES] {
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
        let texel = radius * 2.0 / crate::knobs::shadows() as f32;
        let x = (center.x / texel).round() * texel;
        let y = (center.y / texel).round() * texel;
        let projection = rh::proj::directx::orthographic(
            x - radius,
            x + radius,
            y - radius,
            y + radius,
            -center.z - radius - REACH,
            -center.z + radius,
        );
        (projection * from_sun, texel)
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
        output: &wgpu::TextureView,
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

/// A square shadow map with `count` layers: all of them, for shaders to read, and each by itself, to
/// draw to.
pub fn layers(
    device: &wgpu::Device,
    label: &str,
    size: u32,
    count: usize,
) -> (wgpu::TextureView, Vec<wgpu::TextureView>) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: count as u32,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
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
    (texture.create_view(&Default::default()), parts)
}

pub struct Shadows {
    /// All parts, for the lighting to read.
    pub map: wgpu::TextureView,
    parts: Vec<wgpu::TextureView>,
    pub caster: Caster,
    bindings: [Bindings; CASCADES],
    /// Tells how much of a small area is closer to the light than a point.
    pub sampler: wgpu::Sampler,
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
        let (map, parts) = layers(device, "shadows", size, CASCADES);
        let caster = Caster::new(device, graphs);
        Self {
            map,
            parts,
            bindings: bind(device, &caster, frame_buffer, data, visibility),
            caster,
            sampler: gfx::shadow_sampler(device, "shadows"),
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

    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        data: &SceneData,
        visibility: &Visibility,
        voxels: Option<&VoxelTrees>,
        drawn: [bool; CASCADES],
        profiler: &mut Option<&mut Profiler>,
    ) {
        for (index, name) in NAMES.into_iter().enumerate() {
            if !drawn[index] {
                continue;
            }
            let timer = profiler.as_mut().map(|profiler| profiler.render(name));
            self.caster.draw(
                encoder,
                name,
                &self.parts[index],
                &self.bindings[index],
                (data, visibility, index + 1, voxels),
                timer,
            );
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
        for (index, (view, _)) in views.into_iter().enumerate() {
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
}
