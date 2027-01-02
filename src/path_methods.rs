//! What the ways to follow light remember between samples. Each has a shader in
//! shaders/path_methods/ that path_trace.wgsl is put together with.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, UVec2};

use crate::path_settings::Method;

/// The most paths that light from another pixel stands for. More are calmer, but neighbors get more
/// alike, which the denoiser of pictures that move takes for something in the scene. So there are
/// fewer with it.
const REUSE: [u32; 2] = [5, 2];
/// How many samples it takes until shared light stands for one path less. After all of them, no
/// light is shared any more, so that the picture gets as exact as without.
const FADE: u32 = 8;
/// After how many paths a place starts to forget what it learned: while nothing moves, and while objects do.
const MOST: [u32; 2] = [4096, 64];
/// How often the camera can move before what is known of all places is thrown away, or the table would
/// fill up with those that are no longer seen.
const MOVES: u32 = 2000;

/// The end of `Part` in path_trace.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Recalled {
    previous: Mat4,
    previous_inverse: Mat4,
    reuse: u32,
    most: u32,
    padding: [u32; 2],
}

/// What a method of path tracing remembers from one sample to the next, on the graphics card.
pub struct Memory {
    method: Method,
    pub buffer: Option<wgpu::Buffer>,
    /// The half to write next, for methods that remember pixels.
    pub half: u32,
    /// How the other half was drawn: the size of its blocks, and from the world to the screen and back.
    written: Option<(u32, [Mat4; 2])>,
    /// Nothing in it is true any more.
    is_wrong: bool,
    moves: u32,
}

/// The shader's code for a method.
pub fn code(method: Method) -> &'static str {
    match method {
        Method::BruteForce => include_str!("shaders/path_methods/plain.wgsl"),
        Method::Restir => include_str!("shaders/path_methods/restir.wgsl"),
        Method::LightCache => concat!(
            include_str!("shaders/path_methods/light_cache.wgsl"),
            include_str!("shaders/path_methods/cells.wgsl")
        ),
    }
}

impl Memory {
    pub fn new(device: &wgpu::Device, method: Method, size: UVec2) -> Self {
        let limits = device.limits();
        let largest = (limits.max_buffer_size).min(limits.max_storage_buffer_binding_size);
        let bytes = match method {
            Method::BruteForce => None,
            // Two times two rows of four numbers for each pixel.
            Method::Restir => Some(u64::from(size.element_product()) * 64),
            // `CELLS` and `CELL_WORDS` in the shaders.
            Method::LightCache => Some(262_144 * 5 * 4),
        };
        let buffer = bytes.map(|bytes| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("path memory"),
                size: if bytes > largest { 64 } else { bytes },
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        Self {
            method,
            buffer,
            half: 0,
            written: None,
            is_wrong: false,
            moves: 0,
        }
    }

    pub fn method(&self) -> Method {
        self.method
    }

    /// Call when the scene or the settings changed.
    pub fn forget(&mut self) {
        self.written = None;
        self.is_wrong = true;
    }

    /// Call before a pass that uses it.
    pub fn prepare(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if self.is_wrong || self.moves > MOVES {
            // The pixels are never read before they are written.
            if self.method != Method::Restir
                && let Some(buffer) = &self.buffer
            {
                encoder.clear_buffer(buffer, 0, None);
            }
            self.is_wrong = false;
            self.moves = 0;
        }
    }

    /// False if the graphics card has no buffer that large, so that it remembers nothing.
    pub fn fits(&self) -> bool {
        (self.buffer.as_ref()).is_none_or(|buffer| buffer.size() > 64)
    }

    /// The size of the blocks in the half that is read, or 0 if it can't be.
    pub fn previous_block(&self) -> u32 {
        self.written
            .filter(|_| self.fits())
            .map_or(0, |(block, _)| block)
    }

    /// `sample` is how many samples the picture has, and `moves` if objects do.
    pub fn recall(&self, sample: u32, moves: bool, denoise: bool) -> Recalled {
        let [previous, previous_inverse] = self.written.map_or([Mat4::IDENTITY; 2], |(_, m)| m);
        Recalled {
            previous,
            previous_inverse,
            reuse: REUSE[usize::from(denoise)].saturating_sub(sample / FADE),
            most: MOST[usize::from(moves)],
            padding: [0; 2],
        }
    }

    /// Call when all of the picture was drawn once more, with blocks of this size.
    pub fn finish(&mut self, block: u32, screen: [Mat4; 2]) {
        self.half = 1 - self.half;
        if self.written.is_none_or(|(_, known)| known != screen) {
            self.moves += 1;
        }
        self.written = Some((block, screen));
    }
}

#[cfg(test)]
mod tests {
    use wgpu::naga::{
        front::wgsl,
        valid::{Capabilities, ValidationFlags, Validator},
    };

    use super::*;
    use crate::{gfx, materials::Graphs, path_settings::Choice};

    #[test]
    fn every_method_has_a_shader() {
        let mut method = Method::BruteForce;
        for (index, name) in method.names().iter().enumerate() {
            method.choose(index);
            for has_particles in [false, true] {
                let particles = crate::particles::Traced::code(has_particles);
                let extra = Graphs::default().path_code() + code(method) + particles;
                let source = gfx::full_source(&extra, include_str!("shaders/path_trace.wgsl"));
                let module = wgsl::parse_str(&source)
                    .unwrap_or_else(|error| panic!("{name}: {}", error.emit_to_string(&source)));
                let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
                if let Err(error) = validator.validate(&module) {
                    panic!("{name}: {}", error.emit_to_string(&source));
                }
            }
        }
    }

    #[test]
    fn less_and_less_light_is_shared() {
        let memory = Memory {
            method: Method::Restir,
            buffer: None,
            half: 0,
            written: None,
            is_wrong: false,
            moves: 0,
        };
        let reuse = [0, FADE, 1000].map(|sample| memory.recall(sample, false, false).reuse);
        assert_eq!(reuse, [REUSE[0], REUSE[0] - 1, 0]);
    }
}
