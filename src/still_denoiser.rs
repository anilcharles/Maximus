//! Removes the noise of a path-traced picture that stands still with Open Image Denoise, a library by Intel that has
//! learned what pictures look like: https://www.openimagedenoise.org
//!
//! The library is large and not part of the program. `get-denoiser.sh` fetches it, and releases
//! come with it. Without it, the picture stays as it is.

use std::{
    ffi::{CStr, c_char, c_int, c_void},
    path::PathBuf,
    ptr,
    sync::{
        OnceLock,
        mpsc::{self, Receiver, Sender},
    },
    thread,
};

use glam::UVec2;
use libloading::Library;
use wgpu::{BufferUsages, TextureUsages};

use crate::{
    gfx,
    gpu::Gpu,
    renderer::{HDR_FORMAT, Renderer, Shown},
};

/// The bytes for each pixel: four numbers of 16 bits, as in a texture. The last one is not used.
const STRIDE: usize = 8;
/// The picture is first denoised after this many samples, and then whenever they have doubled.
const FIRST: u32 = 4;

const FILE: &str = if cfg!(target_os = "macos") {
    "libOpenImageDenoise.2.dylib"
} else if cfg!(windows) {
    "OpenImageDenoise.dll"
} else {
    "libOpenImageDenoise.so.2"
};

/// Where the library is, if it is installed. Only looks in places that come with the program.
pub fn library() -> Option<&'static PathBuf> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    let find = || {
        let program = std::env::current_exe().ok()?.canonicalize().ok()?;
        // Next to a released program, in the target folder, and inside of a Mac app. Tests are
        // some folders further down.
        let near = program.parent()?.join("oidn");
        let app = program.parent()?.parent()?.join("Resources/oidn");
        let target = (program.ancestors().skip(2))
            .find(|folder| folder.ends_with("target"))
            .map(|folder| folder.join("oidn"));
        ([near, app].into_iter().chain(target))
            .map(|folder| folder.join("lib").join(FILE))
            .find(|file| file.is_file())
    };
    FOUND.get_or_init(find).as_ref()
}

/// A picture that is being denoised, or has been.
pub struct StillDenoiser {
    collect: wgpu::ComputePipeline,
    jobs: Sender<Job>,
    results: Receiver<Result<Clean, String>>,
    /// Changes whenever the picture starts again, so that late results can be told apart.
    picture: u32,
    /// The samples in the picture that was last sent to be denoised.
    sent: u32,
    is_busy: bool,
    /// It doesn't work, so it isn't tried again.
    has_failed: bool,
    shown: Option<Shown>,
}

struct Job {
    picture: u32,
    size: UVec2,
    /// Mapped, so that it can be read.
    input: wgpu::Buffer,
}

struct Clean {
    picture: u32,
    texture: wgpu::TextureView,
}

impl StillDenoiser {
    pub fn new(gpu: &Gpu) -> Self {
        let (jobs, waiting) = mpsc::channel::<Job>();
        let (sender, results) = mpsc::channel();
        let (device, queue) = (gpu.device.clone(), gpu.queue.clone());
        // It can take seconds without a fast graphics card, and the interface must stay quick.
        thread::spawn(move || {
            let filter = library()
                .ok_or_else(|| "it is not installed".to_owned())
                .and_then(Oidn::open);
            for job in waiting {
                let result = match &filter {
                    Ok(filter) => clean(&device, &queue, filter, &job),
                    Err(error) => Err(error.clone()),
                };
                if sender.send(result).is_err() {
                    return;
                }
            }
        });
        let module = gfx::shader(&gpu.device, "still", include_str!("shaders/still.wgsl"));
        Self {
            collect: gfx::compute_pipeline(&gpu.device, "still", &module, "main"),
            jobs,
            results,
            picture: 0,
            sent: 0,
            is_busy: false,
            has_failed: false,
            shown: None,
        }
    }

    /// Call when the picture starts again.
    pub fn restart(&mut self) {
        self.picture += 1;
        self.sent = 0;
        self.shown = None;
    }

    /// The denoised picture for `Renderer::tonemap_from`, once there is one.
    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }

    /// Takes a finished result. Returns true if there is a new picture to show.
    pub fn receive(&mut self, gpu: &Gpu, renderer: &Renderer) -> Result<bool, String> {
        if !self.is_busy {
            return Ok(false);
        }
        // Lets wgpu notice that the job can be read.
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        let Ok(result) = self.results.try_recv() else {
            return Ok(false);
        };
        self.is_busy = false;
        let clean = result.inspect_err(|_| {
            self.has_failed = true;
            // It would never get better.
            self.shown = None;
        })?;
        if clean.picture != self.picture {
            return Ok(false);
        }
        self.shown = Some(renderer.bind_tonemap(&gpu.device, &clean.texture));
        Ok(true)
    }

    /// True if the picture should be denoised now. `all` is how many samples there will be.
    pub fn is_due(&self, samples: u32, all: u32) -> bool {
        let next = (self.sent * 2).max(FIRST).min(all);
        !self.is_busy && !self.has_failed && samples >= next && samples > self.sent
    }

    /// True if there is nothing to wait for in a picture with so many samples.
    pub fn is_done(&self, samples: u32) -> bool {
        self.has_failed || !self.is_busy && self.sent == samples
    }

    /// Starts to denoise the picture. `total` is the exact one, with whole samples only.
    pub fn send(&mut self, gpu: &Gpu, renderer: &Renderer, total: &wgpu::Buffer, samples: u32) {
        let device = &gpu.device;
        let size = renderer.size();
        let bytes = size.element_product() as usize * STRIDE;
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: bytes as u64,
                usage,
                mapped_at_creation: false,
            })
        };
        let collected = buffer(
            "still picture",
            BufferUsages::STORAGE | BufferUsages::COPY_SRC,
        );
        let input = buffer(
            "still picture to read",
            BufferUsages::MAP_READ | BufferUsages::COPY_DST,
        );
        let bindings = gfx::bind(
            device,
            &self.collect.get_bind_group_layout(0),
            &[
                (0, renderer.frame_buffer().as_entire_binding()),
                (1, total.as_entire_binding()),
                (2, collected.as_entire_binding()),
            ],
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        let (pipeline, area) = (&self.collect, size.into());
        gfx::compute(&mut encoder, &mut None, "still", pipeline, &bindings, area);
        encoder.copy_buffer_to_buffer(&collected, 0, &input, 0, bytes as u64);
        gpu.queue.submit([encoder.finish()]);

        let job = Job {
            picture: self.picture,
            size,
            input: input.clone(),
        };
        let jobs = self.jobs.clone();
        input.map_async(wgpu::MapMode::Read, .., move |_| {
            // If it can't be read, `clean` finds out.
            let _ = jobs.send(job);
        });
        self.is_busy = true;
        self.sent = samples;
    }
}

fn clean(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    filter: &Oidn,
    job: &Job,
) -> Result<Clean, String> {
    let input = (job.input.get_mapped_range(..)).map_err(|error| error.to_string())?;
    let output = filter.run(&input, job.size)?;
    let usage = TextureUsages::COPY_DST;
    let texture = gfx::texture(device, "clean picture", job.size.into(), HDR_FORMAT, usage);
    queue.write_texture(
        texture.texture().as_image_copy(),
        &output,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(job.size.x * STRIDE as u32),
            rows_per_image: None,
        },
        texture.texture().size(),
    );
    Ok(Clean {
        picture: job.picture,
        texture,
    })
}

type Handle = *mut c_void;

/// Declares the functions of the library that are used, as in its oidn.h.
macro_rules! functions {
    ($($name:ident = $symbol:literal: fn($($part:ty),*) $(-> $result:ty)?;)*) => {
        struct Functions {
            $($name: unsafe extern "C" fn($($part),*) $(-> $result)?,)*
        }

        impl Functions {
            /// # Safety
            /// `library` has to be Open Image Denoise 2, and must never be closed.
            unsafe fn load(library: &Library) -> Result<Self, libloading::Error> {
                // SAFETY: the types are those of oidn.h, which stay the same in all of version 2.
                Ok(unsafe { Self { $($name: *library.get($symbol)?,)* } })
            }
        }
    };
}

functions! {
    new_device = b"oidnNewDevice": fn(c_int) -> Handle;
    commit_device = b"oidnCommitDevice": fn(Handle);
    device_error = b"oidnGetDeviceError": fn(Handle, *mut *const c_char) -> c_int;
    release_device = b"oidnReleaseDevice": fn(Handle);
    new_buffer = b"oidnNewBuffer": fn(Handle, usize) -> Handle;
    write_buffer = b"oidnWriteBuffer": fn(Handle, usize, usize, *const c_void);
    read_buffer = b"oidnReadBuffer": fn(Handle, usize, usize, *mut c_void);
    release_buffer = b"oidnReleaseBuffer": fn(Handle);
    new_filter = b"oidnNewFilter": fn(Handle, *const c_char) -> Handle;
    set_image = b"oidnSetFilterImage":
        fn(Handle, *const c_char, Handle, c_int, usize, usize, usize, usize, usize);
    set_bool = b"oidnSetFilterBool": fn(Handle, *const c_char, bool);
    commit_filter = b"oidnCommitFilter": fn(Handle);
    execute_filter = b"oidnExecuteFilter": fn(Handle);
    release_filter = b"oidnReleaseFilter": fn(Handle);
}

/// `OIDN_DEVICE_TYPE_DEFAULT`: the fastest one there is.
const ANY_DEVICE: c_int = 0;
/// `OIDN_FORMAT_HALF3`: three numbers of 16 bits.
const HALF3: c_int = 259;

/// The library, ready to be used on one thread.
struct Oidn {
    call: Functions,
    device: Handle,
}

impl Oidn {
    fn open(path: &PathBuf) -> Result<Self, String> {
        // SAFETY: only finds the library that comes with the program, and closing it is never
        // safe, because it has threads of its own.
        let call = unsafe {
            let library = Self::load(path).map_err(|error| error.to_string())?;
            let library = Box::leak(Box::new(library));
            Functions::load(library).map_err(|error| error.to_string())?
        };
        // SAFETY: a device may be missing, which `check` finds out.
        let device = unsafe { (call.new_device)(ANY_DEVICE) };
        let oidn = Self { call, device };
        if !device.is_null() {
            // SAFETY: the device was just made.
            unsafe { (oidn.call.commit_device)(device) };
        }
        oidn.check()?;
        Ok(oidn)
    }

    #[cfg(not(windows))]
    unsafe fn load(path: &PathBuf) -> Result<Library, libloading::Error> {
        // SAFETY: up to the caller.
        unsafe { Library::new(path) }
    }

    /// Also finds the other files of the library, which are next to it.
    #[cfg(windows)]
    unsafe fn load(path: &PathBuf) -> Result<Library, libloading::Error> {
        use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library};
        // SAFETY: up to the caller.
        unsafe { Library::load_with_flags(path, LOAD_WITH_ALTERED_SEARCH_PATH) }.map(Into::into)
    }

    /// Fails if anything went wrong since the last time.
    fn check(&self) -> Result<(), String> {
        let mut text = ptr::null();
        // SAFETY: the device may be null, which asks why there is none. The text stays until the
        // next call on this thread.
        unsafe {
            let error = (self.call.device_error)(self.device, &mut text);
            if error == 0 && !self.device.is_null() {
                Ok(())
            } else if text.is_null() {
                Err(format!("error {error}"))
            } else {
                Err(CStr::from_ptr(text).to_string_lossy().into_owned())
            }
        }
    }

    /// Denoises what still.wgsl wrote.
    fn run(&self, input: &[u8], size: UVec2) -> Result<Vec<u8>, String> {
        let (width, height) = (size.x as usize, size.y as usize);
        assert_eq!(input.len(), width * height * STRIDE);
        let mut output = vec![0; input.len()];
        let call = &self.call;
        // SAFETY: the buffers are as large as the images in them, which was checked above, and
        // nothing is used after it is released. Without memory for a buffer it is null, which the
        // first check finds out.
        unsafe {
            let from = (call.new_buffer)(self.device, input.len());
            let to = (call.new_buffer)(self.device, output.len());
            let filter = (call.new_filter)(self.device, c"RT".as_ptr());
            let mut run = || {
                self.check()?;
                (call.write_buffer)(from, 0, input.len(), input.as_ptr().cast());
                // What doesn't belong to the picture would otherwise be anything.
                (call.write_buffer)(to, 0, output.len(), output.as_ptr().cast());
                for (name, buffer) in [(c"color", from), (c"output", to)] {
                    let name = name.as_ptr();
                    (call.set_image)(filter, name, buffer, HALF3, width, height, 0, STRIDE, 0);
                }
                (call.set_bool)(filter, c"hdr".as_ptr(), true);
                (call.commit_filter)(filter);
                (call.execute_filter)(filter);
                (call.read_buffer)(to, 0, output.len(), output.as_mut_ptr().cast());
                self.check()
            };
            let result = run();
            for buffer in [from, to] {
                if !buffer.is_null() {
                    (call.release_buffer)(buffer);
                }
            }
            if !filter.is_null() {
                (call.release_filter)(filter);
            }
            result?;
        }
        Ok(output)
    }
}

impl Drop for Oidn {
    fn drop(&mut self) {
        if !self.device.is_null() {
            // SAFETY: nothing else uses it any more.
            unsafe { (self.call.release_device)(self.device) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The number that 16 bits stand for. Only for those from about 0.0001 to 65504.
    fn number(half: [u8; 2]) -> f32 {
        let bits = u32::from(u16::from_le_bytes(half));
        f32::from_bits((bits << 13) + (112 << 23))
    }

    /// Needs no graphics card. Where the library has to be there, `NEEDS_DENOISER` is set.
    #[test]
    fn noise_is_removed() {
        let Some(path) = library() else {
            assert!(
                std::env::var_os("NEEDS_DENOISER").is_none(),
                "not installed"
            );
            return;
        };
        let size = UVec2::new(64, 48);
        // Half of the pixels are 0 and the others 1, in no order.
        let mut state = 1_u32;
        let input: Vec<u8> = (0..size.element_product())
            .flat_map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let light = if state >> 31 == 0 { 0 } else { 0x3c00_u16 };
                [light, light, light, 0].map(u16::to_le_bytes)
            })
            .flatten()
            .collect();
        let output = Oidn::open(path).unwrap().run(&input, size).unwrap();
        for pixel in output.chunks(STRIDE) {
            let light = number([pixel[0], pixel[1]]);
            assert!((0.2..0.8).contains(&light), "{light}");
        }
    }
}
