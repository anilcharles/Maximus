//! Lets the processor follow paths of light, for computers whose graphics card can't, or is busy.
//!
//! It runs the same shaders as a graphics card, so the picture is the same. On Windows, WARP does
//! that, which comes with the system but needs a newer shader compiler. Elsewhere it is lavapipe, a
//! part of Mesa, which Linux has as a package: https://docs.mesa3d.org/drivers/llvmpipe.html
//! `get-cpu-renderer.sh` fetches lavapipe for a Mac and the shader compiler for Windows.

use std::error::Error;

#[cfg(unix)]
pub use lavapipe::{adapter, request_device};
#[cfg(windows)]
pub use warp::{adapter, request_device, why};

/// True if the processor can follow light here.
pub fn is_there() -> bool {
    #[cfg(unix)]
    return lavapipe::file().is_some();
    #[cfg(windows)]
    return warp::can_trace();
}

/// What the maker calls the processor.
pub fn name() -> String {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let find = || {
        let found = brand().map(|name| name.split_whitespace().collect::<Vec<_>>().join(" "));
        found
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Processor".into())
    };
    NAME.get_or_init(find).clone()
}

#[cfg(target_arch = "x86_64")]
fn brand() -> Option<String> {
    use std::arch::x86_64::__cpuid;
    const FIRST: u32 = 0x8000_0002;
    const LAST: u32 = 0x8000_0004;
    if __cpuid(0x8000_0000).eax < LAST {
        return None;
    }
    let parts = (FIRST..=LAST).flat_map(|part| {
        let found = __cpuid(part);
        [found.eax, found.ebx, found.ecx, found.edx]
    });
    let text: Vec<u8> = parts.flat_map(u32::to_le_bytes).collect();
    let text = text.split(|byte| *byte == 0).next()?;
    Some(String::from_utf8_lossy(text).into_owned())
}

#[cfg(all(target_os = "macos", not(target_arch = "x86_64")))]
fn brand() -> Option<String> {
    let mut command = std::process::Command::new("/usr/sbin/sysctl");
    let output = command.args(["-n", "machdep.cpu.brand_string"]).output();
    String::from_utf8(output.ok()?.stdout).ok()
}

#[cfg(not(any(target_os = "macos", target_arch = "x86_64")))]
fn brand() -> Option<String> {
    None
}

type Adapter = (wgpu::Instance, wgpu::Adapter);

#[cfg(windows)]
mod warp {
    use wgpu::hal::api::Dx12;
    use windows::Win32::Graphics::{
        Direct3D::D3D_FEATURE_LEVEL_12_0,
        Direct3D12::{
            D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC,
            D3D12_COMMAND_QUEUE_FLAG_DISABLE_GPU_TIMEOUT, D3D12CreateDevice, ID3D12CommandQueue,
            ID3D12Device,
        },
    };

    use super::{Adapter, Error};
    use crate::install;

    pub fn adapter() -> Result<Adapter, Box<dyn Error>> {
        let compiler = install::beside("cpu-renderer", "dxcompiler.dll")
            .ok_or("Microsoft's shader compiler is not installed")?;
        let mut wanted = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        wanted.backends = wgpu::Backends::DX12;
        // The one that comes with Windows knows no ray queries.
        wanted.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::DynamicDxc {
            dxc_path: compiler.to_string_lossy().into_owned(),
        };
        let instance = wgpu::Instance::new(wanted);
        let found = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::DX12))
            .into_iter()
            .find(|adapter| adapter.get_info().device_type == wgpu::DeviceType::Cpu);
        Ok((instance, found.ok_or("Windows has no WARP here")?))
    }

    struct Seen(ID3D12Device);
    unsafe impl Send for Seen {}
    static SEEN: std::sync::Mutex<Option<Seen>> = std::sync::Mutex::new(None);

    pub fn why() {
        use windows::{Win32::Graphics::Direct3D12::*, core::Interface};
        let seen = SEEN.lock().unwrap();
        let Some(Seen(device)) = &*seen else { return };
        unsafe {
            println!("REMOVED {:?}", device.GetDeviceRemovedReason());
            if let Ok(dred) = device.cast::<ID3D12DeviceRemovedExtendedData>() {
                match dred.GetPageFaultAllocationOutput() {
                    Ok(fault) => println!("FAULT at {:#x}", fault.PageFaultVA),
                    Err(error) => println!("FAULT {error:?}"),
                }
                match dred.GetAutoBreadcrumbsOutput() {
                    Ok(crumbs) => {
                        let mut node = crumbs.pHeadAutoBreadcrumbNode;
                        while let Some(known) = node.as_ref() {
                            let done = known.pLastBreadcrumbValue.as_ref().copied();
                            println!("CRUMB {done:?} of {}", known.BreadcrumbCount);
                            for index in 0..known.BreadcrumbCount {
                                print!(" {}", (*known.pCommandHistory.add(index as usize)).0);
                            }
                            println!();
                            node = known.pNext;
                        }
                    }
                    Err(error) => println!("CRUMBS {error:?}"),
                }
            }
        }
    }

    /// Older versions of Windows can't.
    pub fn can_trace() -> bool {
        static FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *FOUND.get_or_init(|| {
            adapter().is_ok_and(|(_, adapter)| {
                let needed = wgpu::Features::EXPERIMENTAL_RAY_QUERY;
                adapter.features().contains(needed)
            })
        })
    }

    /// Windows stops a graphics card that is busy for more than two seconds, and the processor too. It
    /// can need that long only to get the shader ready, so here it may take its time.
    pub async fn request_device(
        adapter: &wgpu::Adapter,
        wanted: &wgpu::DeviceDescriptor<'_>,
    ) -> Result<(wgpu::Device, wgpu::Queue), Box<dyn Error>> {
        unsafe {
            use windows::Win32::Graphics::Direct3D12::*;
            let mut dred: Option<ID3D12DeviceRemovedExtendedDataSettings> = None;
            let asked = D3D12GetDebugInterface(&mut dred);
            println!("dred {asked:?}");
            if let Some(dred) = dred {
                dred.SetAutoBreadcrumbsEnablement(D3D12_DRED_ENABLEMENT_FORCED_ON);
                dred.SetPageFaultEnablement(D3D12_DRED_ENABLEMENT_FORCED_ON);
            }
        }
        // SAFETY: only used to open a device.
        let Some(known) = (unsafe { adapter.as_hal::<Dx12>() }) else {
            return Ok(adapter.request_device(wanted).await?);
        };
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: the adapter is alive, and `device` is where the new device goes.
        unsafe {
            D3D12CreateDevice(&**known.raw_adapter(), D3D_FEATURE_LEVEL_12_0, &mut device)?;
        }
        let device = device.ok_or("Windows gave no device")?;
        *SEEN.lock().unwrap() = Some(Seen(device.clone()));
        let patient = D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
            Flags: D3D12_COMMAND_QUEUE_FLAG_DISABLE_GPU_TIMEOUT,
            ..Default::default()
        };
        // SAFETY: the device was just made.
        let queue: ID3D12CommandQueue = unsafe { device.CreateCommandQueue(&patient)? };
        // SAFETY: both were made for this adapter, by the Direct3D that wgpu uses too.
        let opened = unsafe {
            known.device_from_raw(
                device,
                queue,
                wanted.required_features,
                &wanted.required_limits,
                &wanted.memory_hints,
            )?
        };
        drop(known);
        // SAFETY: the device was opened for this adapter, with these features.
        Ok(unsafe { adapter.create_device_from_hal::<Dx12>(opened, wanted)? })
    }
}

#[cfg(unix)]
mod lavapipe {
    use std::{ffi::c_char, path::PathBuf, sync::OnceLock};

    use ash::vk;
    use libloading::Library;
    use wgpu::hal::{self, api::Vulkan};

    use super::{Adapter, Error};
    use crate::install;

    /// The library, which stays loaded: its threads could outlive whoever used it.
    fn library() -> Result<&'static Library, Box<dyn Error>> {
        static LOADED: OnceLock<Result<Library, String>> = OnceLock::new();
        let load = || {
            let file = file().ok_or("lavapipe is not installed")?;
            // SAFETY: loading it only sets up its own data.
            unsafe { Library::new(file) }.map_err(|error| error.to_string())
        };
        LOADED
            .get_or_init(load)
            .as_ref()
            .map_err(|error| error.as_str().into())
    }

    /// Where the library is, if it is installed.
    pub fn file() -> Option<&'static PathBuf> {
        static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
        let find = || {
            if cfg!(target_os = "macos") {
                return install::beside("cpu-renderer", "libvulkan_lvp.dylib");
            }
            const FOLDERS: [&str; 4] = [
                "/usr/lib/x86_64-linux-gnu",
                "/usr/lib/aarch64-linux-gnu",
                "/usr/lib64",
                "/usr/lib",
            ];
            (FOLDERS.iter())
                .map(|folder| PathBuf::from(folder).join("libvulkan_lvp.so"))
                .find(|file| file.is_file())
        };
        FOUND.get_or_init(find).as_ref()
    }

    /// Drivers have a function of their own to find all others. Going through it needs no Vulkan
    /// loader, which a Mac doesn't have.
    pub fn adapter() -> Result<Adapter, Box<dyn Error>> {
        type Find =
            unsafe extern "system" fn(vk::Instance, *const c_char) -> vk::PFN_vkVoidFunction;
        let library = library()?;
        // SAFETY: every Vulkan driver has this function, with these types.
        let find = unsafe { *library.get::<Find>(b"vk_icdGetInstanceProcAddr\0")? };
        let functions = ash::StaticFn {
            get_instance_proc_addr: find,
        };
        // SAFETY: the functions are those of a Vulkan driver, and the library stays loaded.
        let entry = unsafe { ash::Entry::from_static_fn(functions) };
        let flags = wgpu::InstanceFlags::empty();
        let version = vk::API_VERSION_1_3;
        let extensions = hal::vulkan::Instance::desired_extensions(&entry, version, flags)?;
        let names: Vec<_> = extensions.iter().map(|name| name.as_ptr()).collect();
        let about = vk::ApplicationInfo::default().api_version(version);
        let wanted = vk::InstanceCreateInfo::default()
            .application_info(&about)
            .enabled_extension_names(&names);
        // SAFETY: the driver has all of these extensions, and what they point to is still there.
        let raw = unsafe { entry.create_instance(&wanted, None)? };
        // SAFETY: the instance was just made like this.
        let instance = unsafe {
            hal::vulkan::Instance::from_raw(
                entry,
                raw,
                version,
                0,
                None,
                extensions,
                flags,
                wgpu::MemoryBudgetThresholds::default(),
                false,
                wgpu::VulkanSwapchainKind::Native,
                None,
                None,
            )?
        };
        // SAFETY: nothing else uses it.
        let instance = unsafe { wgpu::Instance::from_hal::<Vulkan>(instance) };
        let found = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
        let found = found
            .into_iter()
            .next()
            .ok_or("lavapipe found no processor")?;
        Ok((instance, found))
    }

    /// `wgpu` expects that Vulkan on a Mac only has a part of what it should have, and asks for the
    /// extension that says so. lavapipe has all of it, and so refuses.
    pub async fn request_device(
        adapter: &wgpu::Adapter,
        wanted: &wgpu::DeviceDescriptor<'_>,
    ) -> Result<(wgpu::Device, wgpu::Queue), Box<dyn Error>> {
        if cfg!(target_os = "macos") {
            // SAFETY: only used to open a device.
            let known = unsafe { adapter.as_hal::<Vulkan>() };
            if let Some(known) = known {
                let is_there = known
                    .physical_device_capabilities()
                    .supports_extension(ash::khr::portability_subset::NAME);
                let fits = move |args: hal::vulkan::CreateDeviceCallbackArgs<'_, '_, '_>| {
                    (args.extensions)
                        .retain(|name| is_there || *name != ash::khr::portability_subset::NAME);
                };
                // SAFETY: nothing uses the extension that is left out.
                let device = unsafe {
                    known.open_with_callback(
                        wanted.required_features,
                        &wanted.required_limits,
                        &wanted.memory_hints,
                        Some(Box::new(fits)),
                    )?
                };
                drop(known);
                // SAFETY: the device was opened for this adapter, with these features.
                return Ok(unsafe { adapter.create_device_from_hal::<Vulkan>(device, wanted)? });
            }
        }
        Ok(adapter.request_device(wanted).await?)
    }
}
