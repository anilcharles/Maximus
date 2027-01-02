//! NVIDIA's DLSS: makes a small picture large.
//!
//! Only in programs built with `--features dlss`, because NVIDIA's license does not fit an
//! open-source project: see get-dlss.sh. Everywhere else, and on graphics cards that can't do it,
//! there is no `Dlss`, and upscaler.rs does the upscaling.

/// Whether this program was built with DLSS. Otherwise, it says nothing about it.
pub const IS_BUILT_IN: bool = cfg!(all(feature = "dlss", not(target_os = "macos")));
/// Why it can't be switched on.
pub const NEEDED: &str = "This needs a GeForce RTX graphics card from NVIDIA, with Vulkan.";

/// How large DLSS wants the picture to be drawn. NVIDIA names its modes, and gives each a size.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Mode {
    pub name: &'static str,
    /// What it is for.
    pub about: &'static str,
    /// In percent of the width and height.
    pub scale: u32,
}

/// From the sharpest to the fastest.
pub const MODES: [Mode; 5] = [
    Mode {
        name: "DLAA",
        about: "Draws at the full size, for the smoothest edges. Slower than without DLSS.",
        scale: 100,
    },
    Mode {
        name: "Quality",
        about: "Draws at 67%, and looks about as good as the full size.",
        scale: 67,
    },
    Mode {
        name: "Balanced",
        about: "Draws at 58%.",
        scale: 58,
    },
    Mode {
        name: "Performance",
        about: "Draws at 50%. For 4K screens.",
        scale: 50,
    },
    Mode {
        name: "Ultra Performance",
        about: "Draws at 33%. Only for 8K screens, and blurry on others.",
        scale: 33,
    },
];

/// The place in `MODES` of the one that is closest to a size in percent.
pub fn mode(scale: u32) -> usize {
    let places = 0..MODES.len();
    let nearest = places.min_by_key(|place| MODES[*place].scale.abs_diff(scale));
    nearest.expect("there are modes")
}

#[cfg(all(feature = "dlss", not(target_os = "macos")))]
pub use ngx::{Dlss, Scaler};

#[cfg(all(feature = "dlss", not(target_os = "macos")))]
mod ngx;

#[cfg(not(all(feature = "dlss", not(target_os = "macos"))))]
pub use missing::{Dlss, Scaler};

/// Stands in for all of it. None of these can be made.
#[cfg(not(all(feature = "dlss", not(target_os = "macos"))))]
mod missing {
    use std::convert::Infallible;

    use glam::UVec2;

    use crate::upscaler::Input;

    #[derive(Clone)]
    pub struct Dlss(Infallible);

    impl Dlss {
        pub fn instance(_: &wgpu::InstanceDescriptor) -> Option<wgpu::Instance> {
            None
        }

        pub fn open(
            _: &wgpu::Adapter,
            _: &wgpu::DeviceDescriptor,
        ) -> Option<(wgpu::Device, wgpu::Queue, Self)> {
            None
        }

        pub fn scaler(&self, _: &wgpu::Queue, _: UVec2, _: u32) -> Option<Scaler> {
            match self.0 {}
        }
    }

    pub struct Scaler(Infallible);

    impl Scaler {
        pub fn size(&self) -> UVec2 {
            match self.0 {}
        }

        pub fn encode(
            &mut self,
            _: &mut wgpu::CommandEncoder,
            _: &Input,
        ) -> Option<wgpu::CommandBuffer> {
            match self.0 {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SCALES;

    #[test]
    fn every_size_belongs_to_a_mode() {
        for (place, known) in MODES.iter().enumerate() {
            assert_eq!(mode(known.scale), place);
            assert!(SCALES.contains(&known.scale), "{}", known.name);
        }
        let name = |scale| MODES[mode(scale)].name;
        assert_eq!([name(80), name(90)], ["Quality", "DLAA"]);
        assert_eq!([name(60), name(40)], ["Balanced", "Ultra Performance"]);
    }
}
