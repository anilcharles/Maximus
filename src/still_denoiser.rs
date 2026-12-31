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
use half::f16;
use libloading::Library;
use wgpu::{BufferUsages, TextureUsages};

use crate::{
    gfx,
    gpu::Gpu,
    path_settings::{CleanUp, Guides, Prefilter, Quality},
    renderer::{HDR_FORMAT, Renderer, Shown},
};

/// The bytes for each pixel: four numbers of 16 bits, as in a texture. The last one is not used.
const STRIDE: usize = 8;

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
    results: Receiver<Result<Clean, Failure>>,
    /// Changes whenever the picture starts again, so that late results can be told apart.
    picture: u32,
    /// The samples in the picture that was last sent to be denoised.
    sent: u32,
    is_busy: bool,
    /// It doesn't work, so it isn't tried again.
    has_failed: bool,
    how: Option<CleanUp>,
    shown: Option<Shown>,
}

struct Job {
    picture: u32,
    size: UVec2,
    how: CleanUp,
    /// Mapped, so that it can be read.
    input: wgpu::Buffer,
}

/// The picture that failed, and why.
type Failure = (u32, String);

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
            let mut known: Option<(bool, Result<Oidn, String>)> = None;
            for job in waiting {
                let on_gpu = job.how.on_gpu;
                let (_, filter) = match known.take() {
                    Some(filter) if filter.0 == on_gpu => known.insert(filter),
                    _ => {
                        let path = library().ok_or_else(|| "it is not installed".to_owned());
                        known.insert((on_gpu, path.and_then(|path| Oidn::open(path, on_gpu))))
                    }
                };
                let result = match filter {
                    Ok(filter) => clean(&device, &queue, filter, &job),
                    Err(error) => Err(error.clone()),
                };
                let result = result.map_err(|error| (job.picture, error));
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
            how: None,
            shown: None,
        }
    }

    /// Call when the picture starts again.
    pub fn restart(&mut self) {
        self.picture += 1;
        self.sent = 0;
        self.shown = None;
    }

    /// Does the picture again if it should be cleaned up in another way. What is shown stays until then.
    pub fn follow(&mut self, how: CleanUp) {
        if self.how != Some(how) {
            self.how = Some(how);
            self.picture += 1;
            self.sent = 0;
            self.has_failed = false;
        }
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
        let clean = match result {
            Ok(clean) => clean,
            // It may work with the settings of now.
            Err((picture, _)) if picture != self.picture => return Ok(false),
            Err((_, error)) => {
                self.has_failed = true;
                // It would never get better.
                self.shown = None;
                return Err(error);
            }
        };
        if clean.picture != self.picture {
            return Ok(false);
        }
        self.shown = Some(renderer.bind_tonemap(&gpu.device, &clean.texture));
        Ok(true)
    }

    /// True if the picture should be denoised now: at `first` samples, and then whenever they have
    /// doubled. `all` is how many there will be.
    pub fn is_due(&self, samples: u32, first: u32, all: u32) -> bool {
        let next = (self.sent * 2).max(first).min(all);
        !self.is_busy && !self.has_failed && samples >= next && samples > self.sent
    }

    /// True if there is nothing to wait for in a picture with so many samples.
    pub fn is_done(&self, samples: u32) -> bool {
        self.has_failed || !self.is_busy && self.sent == samples
    }

    /// Starts to denoise the picture. `total` is the exact one, with whole samples only, and may have
    /// guides. Call `follow` before.
    pub fn send(&mut self, gpu: &Gpu, renderer: &Renderer, total: &wgpu::Buffer, samples: u32) {
        let device = &gpu.device;
        let size = renderer.size();
        let Some(mut how) = self.how else { return };
        let picture = size.element_product() as usize * STRIDE;
        // Each pixel of a picture takes 16 bytes there.
        if total.size() < 3 * 2 * picture as u64 {
            how.guides = Guides::None;
        }
        let bytes = picture * (1 + how.guides as usize);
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
            how,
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
    let output = filter.run(&input, job.size, job.how)?;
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
    set_int = b"oidnSetFilterInt": fn(Handle, *const c_char, c_int);
    set_bool = b"oidnSetFilterBool": fn(Handle, *const c_char, bool);
    commit_filter = b"oidnCommitFilter": fn(Handle);
    execute_filter = b"oidnExecuteFilter": fn(Handle);
    release_filter = b"oidnReleaseFilter": fn(Handle);
}

/// `OIDN_DEVICE_TYPE_DEFAULT`: the fastest one there is.
const ANY_DEVICE: c_int = 0;
/// `OIDN_DEVICE_TYPE_CPU`.
const PROCESSOR: c_int = 1;
/// `OIDN_FORMAT_HALF3`: three numbers of 16 bits.
const HALF3: c_int = 259;

/// The library, ready to be used on one thread.
struct Oidn {
    call: Functions,
    device: Handle,
}

impl Oidn {
    fn open(path: &PathBuf, on_gpu: bool) -> Result<Self, String> {
        // SAFETY: only finds the library that comes with the program, and closing it is never
        // safe, because it has threads of its own.
        let call = unsafe {
            let library = Self::load(path).map_err(|error| error.to_string())?;
            let library = Box::leak(Box::new(library));
            Functions::load(library).map_err(|error| error.to_string())?
        };
        // SAFETY: a device may be missing, which `check` finds out.
        let device = unsafe { (call.new_device)(if on_gpu { ANY_DEVICE } else { PROCESSOR }) };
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

    /// Denoises what still.wgsl wrote: the light, and then the guides.
    fn run(&self, input: &[u8], size: UVec2, how: CleanUp) -> Result<Vec<u8>, String> {
        let (width, height) = (size.x as usize, size.y as usize);
        let picture = width * height * STRIDE;
        let guides = &[c"albedo", c"normal"][..how.guides as usize];
        assert_eq!(input.len(), picture * (1 + guides.len()));
        // What doesn't belong to the picture would otherwise be anything.
        let mut output = vec![0; picture];
        let call = &self.call;
        // SAFETY: the buffers are as large as the images in them, which was checked above, and
        // nothing is used after it is released. Without memory for a buffer it is null, which the
        // first check finds out.
        unsafe {
            let from = (call.new_buffer)(self.device, input.len());
            let to = (call.new_buffer)(self.device, output.len());
            let mut run = || {
                self.check()?;
                (call.write_buffer)(from, 0, input.len(), input.as_ptr().cast());
                (call.write_buffer)(to, 0, output.len(), output.as_ptr().cast());
                let places = guides
                    .iter()
                    .zip(1..)
                    .map(|(name, at)| (*name, from, at * picture));
                let is_clean = how.prefilter != Prefilter::Fast && !guides.is_empty();
                if how.prefilter == Prefilter::Accurate {
                    for (name, buffer, place) in places.clone() {
                        let images = [(name, buffer, place), (c"output", buffer, place)];
                        self.filter(&images, size, how.quality, None)?;
                    }
                }
                let images: Vec<_> = [(c"color", from, 0), (c"output", to, 0)]
                    .into_iter()
                    .chain(places)
                    .collect();
                self.filter(&images, size, how.quality, Some(is_clean))?;
                (call.read_buffer)(to, 0, output.len(), output.as_mut_ptr().cast());
                self.check()
            };
            let result = run();
            for buffer in [from, to] {
                if !buffer.is_null() {
                    (call.release_buffer)(buffer);
                }
            }
            result?;
        }
        if how.strength < 1.0 {
            blend(&input[..picture], &mut output, how.strength);
        }
        Ok(output)
    }

    /// Runs one filter. Each image has a buffer and a place in it. With `is_clean`, they show light
    /// that can be brighter than 1, and it says if the guides have no noise.
    ///
    /// # Safety
    /// The buffers have to be large enough.
    unsafe fn filter(
        &self,
        images: &[(&CStr, Handle, usize)],
        size: UVec2,
        quality: Quality,
        is_clean: Option<bool>,
    ) -> Result<(), String> {
        let (width, height) = (size.x as usize, size.y as usize);
        // `OIDN_QUALITY_HIGH`, `_BALANCED` and `_FAST`.
        let quality = match quality {
            Quality::High => 6,
            Quality::Balanced => 5,
            Quality::Fast => 4,
        };
        let call = &self.call;
        // SAFETY: up to the caller. The filter is only released once.
        unsafe {
            let filter = (call.new_filter)(self.device, c"RT".as_ptr());
            for &(name, buffer, place) in images {
                let name = name.as_ptr();
                (call.set_image)(filter, name, buffer, HALF3, width, height, place, STRIDE, 0);
            }
            (call.set_int)(filter, c"quality".as_ptr(), quality);
            if let Some(is_clean) = is_clean {
                (call.set_bool)(filter, c"hdr".as_ptr(), true);
                (call.set_bool)(filter, c"cleanAux".as_ptr(), is_clean);
            }
            (call.commit_filter)(filter);
            (call.execute_filter)(filter);
            if !filter.is_null() {
                (call.release_filter)(filter);
            }
        }
        self.check()
    }
}

/// Mixes the exact picture into the clean one. `strength` is how much of the clean one stays.
fn blend(exact: &[u8], clean: &mut [u8], strength: f32) {
    for (exact, clean) in exact.as_chunks().0.iter().zip(clean.as_chunks_mut().0) {
        let [from, to] = [*exact, *clean].map(|bytes| f16::from_le_bytes(bytes).to_f32());
        let mixed = f16::from_f32(from + (to - from) * strength);
        *clean = mixed.to_le_bytes();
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
    use crate::path_settings::PathSettings;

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
        let usual = PathSettings::default().clean_up();
        let run = |input: &[u8], how: CleanUp| {
            let oidn = Oidn::open(path, how.on_gpu).unwrap();
            let output = oidn.run(input, size, how).unwrap();
            let light = |pixel: &[u8]| f16::from_le_bytes([pixel[0], pixel[1]]).to_f32();
            output.chunks(STRIDE).map(light).collect::<Vec<_>>()
        };
        let alone = CleanUp {
            guides: Guides::None,
            ..usual
        };
        for quality in [Quality::High, Quality::Balanced, Quality::Fast] {
            let how = CleanUp { quality, ..alone };
            for light in run(&input, how) {
                assert!((0.2..0.8).contains(&light), "{light} with {quality:?}");
            }
        }
        let on_processor = CleanUp {
            on_gpu: false,
            ..alone
        };
        assert!(
            run(&input, on_processor)
                .iter()
                .all(|light| (0.2..0.8).contains(light))
        );
        let nothing = CleanUp {
            strength: 0.0,
            ..alone
        };
        assert!(
            run(&input, nothing)
                .iter()
                .all(|light| [0.0, 1.0].contains(light))
        );

        // The left half of the surface is dark, and the light has the same noise as before.
        let colors = (0..size.element_product()).map(|i| if i % size.x < 32 { 0.1 } else { 0.9 });
        let colors: Vec<f32> = colors.collect();
        let bytes = |numbers: [f32; 4]| numbers.map(|n| f16::from_f32(n).to_le_bytes());
        let lit = input
            .chunks(STRIDE)
            .zip(&colors)
            .flat_map(|(pixel, color)| {
                let light = f16::from_le_bytes([pixel[0], pixel[1]]).to_f32() * color;
                bytes([light, light, light, 0.0])
            });
        let albedo = colors
            .iter()
            .flat_map(|&color| bytes([color, color, color, 0.0]));
        let normals = colors.iter().flat_map(|_| bytes([0.0, 0.0, 1.0, 0.0]));
        let guided: Vec<u8> = lit.chain(albedo).chain(normals).flatten().collect();
        let picture = input.len();
        for (guides, pictures) in [(Guides::Albedo, 2), (Guides::AlbedoAndNormal, 3)] {
            for prefilter in [Prefilter::None, Prefilter::Fast, Prefilter::Accurate] {
                let how = CleanUp {
                    guides,
                    prefilter,
                    ..usual
                };
                let output = run(&guided[..picture * pictures], how);
                // Right at the edge between the two, in the middle row.
                let [dark, bright] = [30, 33].map(|x| output[24 * 64 + x]);
                assert!(dark < 0.2 && bright > 0.25, "{dark} {bright} with {how:?}");
            }
        }
    }
}
