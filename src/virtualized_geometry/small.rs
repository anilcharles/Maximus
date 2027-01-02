//! Draws clusters of tiny triangles with a compute shader instead of the graphics card's own triangle
//! drawing, which is made for large ones. For each pixel it keeps the nearest triangle, as one number
//! of 64 bits: the depth above, and which triangle it is below. So the largest number wins, and only
//! graphics cards that can compare 64 bits in one step can do it. Everywhere else, `is_possible` says
//! no, and all clusters are drawn the usual way.

use glam::UVec2;
use wgpu::{BufferUsages as Usage, Features};

use crate::{gfx, profiler::Profiler, scene_data::SceneData};

/// What the graphics card needs.
pub const NEEDED: Features = Features::SHADER_INT64.union(Features::SHADER_INT64_ATOMIC_MIN_MAX);

/// So many buffers `fs_small` reads at once, with the one of virtual texturing. Usually 8 is the most.
pub const BUFFERS: u32 = 9;

/// True if a graphics card can do it.
pub fn fits(adapter: &wgpu::Adapter) -> bool {
    adapter.features().contains(NEEDED)
        && adapter.limits().max_storage_buffers_per_shader_stage >= BUFFERS
}

/// Clusters that are fewer pixels wide are drawn here.
const SMALL: f32 = 48.0;
/// For larger ones, the numbers in small.wgsl could get too large for 32 bits. A wide view stretches
/// what is at its sides, so this leaves some room.
const LARGEST: f32 = 64.0;

/// To measure, this variable says another size instead. 0 switches it off.
const VARIABLE: &str = "MAXIMUS_SMALL_CLUSTERS";

/// The bindings of `count_small`, `draw_small` and `fs_small`, except for the pixels and images.
const BINDINGS: [&[u32]; 3] = [
    &[5, 6, 13],
    &[0, 1, 5, 7, 9, 10, 11, 12, 13],
    &[0, 1, 2, 8, 9, 10, 11, 12, 13, 40],
];

/// The shader that draws them.
pub fn source() -> String {
    [
        include_str!("shared.wgsl"),
        include_str!("corners.wgsl"),
        include_str!("small.wgsl"),
    ]
    .concat()
}

/// The G-buffer's shader that reads what was drawn. `draw` is `draw_source`.
pub fn resolve_source(draw: &str) -> String {
    let with_depth = "struct FragmentOutput {\n    @builtin(frag_depth) depth: f32,";
    draw.replace("struct FragmentOutput {", with_depth) + include_str!("resolve.wgsl")
}

pub struct SmallTriangles {
    count: wgpu::ComputePipeline,
    draw: wgpu::ComputePipeline,
    pub resolve: wgpu::RenderPipeline,
    /// See `SMALL`.
    pub size: f32,
}

pub struct Buffers {
    /// All that the shaders read, by the number of their binding.
    parts: Vec<(u32, wgpu::Buffer)>,
    count: wgpu::BindGroup,
    /// How many groups of `draw_small` to run.
    dispatch: wgpu::Buffer,
    pixels: Option<Pixels>,
}

/// What depends on the size of the picture.
struct Pixels {
    buffer: wgpu::Buffer,
    draw: wgpu::BindGroup,
    resolve: wgpu::BindGroup,
    /// The part that the next picture needs.
    used: u64,
}

fn chosen<'a>(
    parts: &'a [(u32, wgpu::Buffer)],
    wanted: &[u32],
) -> Vec<(u32, wgpu::BindingResource<'a>)> {
    let wanted = parts.iter().filter(|(number, _)| wanted.contains(number));
    let bindings = wanted.map(|(number, buffer)| (*number, buffer.as_entire_binding()));
    bindings.collect()
}

impl SmallTriangles {
    pub fn is_possible(device: &wgpu::Device) -> bool {
        device.features().contains(NEEDED)
            && device.limits().max_storage_buffers_per_shader_stage >= BUFFERS
    }

    /// `resolve` is the pipeline of the G-buffer with `resolve_source`.
    pub fn new(device: &wgpu::Device, resolve: wgpu::RenderPipeline) -> Self {
        let module = gfx::shader(device, "small clusters", &source());
        let wanted = std::env::var(VARIABLE).ok();
        let wanted = wanted.and_then(|size| size.parse::<f32>().ok());
        Self {
            count: gfx::compute_pipeline(device, "count small clusters", &module, "count_small"),
            draw: gfx::compute_pipeline(device, "small clusters", &module, "draw_small"),
            resolve,
            size: wanted.map_or(SMALL, |size| size.clamp(0.0, LARGEST)),
        }
    }

    /// `parts` are the buffers of the scene, by the number of their binding.
    pub fn bind(&self, device: &wgpu::Device, mut parts: Vec<(u32, wgpu::Buffer)>) -> Buffers {
        let dispatch = gfx::buffer(
            device,
            "small cluster dispatch",
            &[[0u32; 4]],
            Usage::STORAGE | Usage::INDIRECT,
        );
        parts.push((6, dispatch.clone()));
        let layout = self.count.get_bind_group_layout(0);
        Buffers {
            count: gfx::bind(device, &layout, &chosen(&parts, BINDINGS[0])),
            parts,
            dispatch,
            pixels: None,
        }
    }

    /// Clusters that are fewer pixels wide are drawn here. 0 if none are.
    pub fn size(&self, buffers: &Buffers) -> f32 {
        buffers.pixels.as_ref().map_or(0.0, |_| self.size)
    }

    /// Makes room for a picture of this size. If the graphics card allows no buffer that large, all
    /// clusters are drawn the usual way.
    pub fn fit(&self, device: &wgpu::Device, data: &SceneData, buffers: &mut Buffers, size: UVec2) {
        let used = u64::from(size.x) * u64::from(size.y) * 8;
        let limits = device.limits();
        let most = (limits.max_storage_buffer_binding_size).min(limits.max_buffer_size);
        if self.size == 0.0 || used > most {
            buffers.pixels = None;
            return;
        }
        // One that is much too large was for a screenshot.
        if let Some(pixels) = &mut buffers.pixels
            && (used..=used * 4).contains(&pixels.buffer.size())
        {
            pixels.used = used;
            return;
        }
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pixels of small clusters"),
            size: used,
            usage: Usage::STORAGE | Usage::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = |layout, wanted, images: bool| {
            let mut resources = chosen(&buffers.parts, wanted);
            resources.push((14, buffer.as_entire_binding()));
            if images {
                resources.extend(data.image_bindings([5, 6, 7]));
            }
            gfx::bind(device, &layout, &resources)
        };
        let draw = bind(self.draw.get_bind_group_layout(0), BINDINGS[1], false);
        let resolve = bind(self.resolve.get_bind_group_layout(0), BINDINGS[2], true);
        buffers.pixels = Some(Pixels {
            draw,
            resolve,
            buffer,
            used,
        });
    }

    /// Draws what the shader that chooses clusters left for this.
    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        profiler: &mut Option<&mut Profiler>,
        buffers: &Buffers,
    ) {
        let Some(pixels) = &buffers.pixels else {
            return;
        };
        encoder.clear_buffer(&pixels.buffer, 0, Some(pixels.used));
        let name = "small clusters";
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(name),
            timestamp_writes: profiler.as_mut().map(|profiler| profiler.compute(name)),
        });
        pass.set_pipeline(&self.count);
        pass.set_bind_group(0, &buffers.count, &[]);
        pass.dispatch_workgroups(1, 1, 1);
        pass.set_pipeline(&self.draw);
        pass.set_bind_group(0, &pixels.draw, &[]);
        pass.dispatch_workgroups_indirect(&buffers.dispatch, 0);
    }

    /// Puts it into the G-buffer.
    pub fn resolve(&self, pass: &mut wgpu::RenderPass, buffers: &Buffers) {
        if let Some(pixels) = &buffers.pixels {
            pass.set_pipeline(&self.resolve);
            pass.set_bind_group(0, &pixels.resolve, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
