//! NVIDIA's DLSS: makes a small picture large.
//!
//! Only in programs built with `--features dlss`, because NVIDIA's license does not fit an
//! open-source project: see get-dlss.sh. Everywhere else, and on graphics cards that can't do it,
//! there is no `Dlss`, and upscaler.rs does the upscaling.

use glam::UVec2;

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

/// In the order that NVIDIA wants in a menu.
pub const MODES: [Mode; 5] = [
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
        about: "Draws at 50%. Good for 4K screens.",
        scale: 50,
    },
    Mode {
        name: "Ultra Performance",
        about: "Draws at 33%. For 4K and 8K screens when speed matters most.",
        scale: 33,
    },
    Mode {
        name: "DLAA",
        about: "Draws at the full size, for the smoothest edges. Slower than without DLSS.",
        scale: 100,
    },
];

/// Whether DLSS does the upscaling, where it can.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Use {
    #[default]
    Off,
    /// The mode that is closest to the chosen size.
    Chosen,
    /// The mode that fits the size of the finished picture.
    Auto,
}

/// The place in `MODES` of the one that is closest to a size in percent.
pub fn mode(scale: u32) -> usize {
    let places = 0..MODES.len();
    let nearest = places.min_by_key(|place| MODES[*place].scale.abs_diff(scale));
    nearest.expect("there are modes")
}

/// The place in `MODES` of the one that NVIDIA advises for pictures of this size. It advises none for
/// those smaller than 1920x1080, but a viewport in the editor mostly is, so that gets the sharpest.
pub fn automatic(output: UVec2) -> usize {
    let pixels = u64::from(output.x) * u64::from(output.y);
    mode(match pixels {
        0..=3_686_400 => 67,         // 2560x1440
        3_686_401..=8_294_400 => 50, // 3840x2160
        _ => 33,
    })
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

        pub fn scaler(&self, _: &wgpu::Queue, _: UVec2, _: usize) -> Option<Scaler> {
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

    #[test]
    fn larger_pictures_get_faster_modes() {
        let name = |x, y| MODES[automatic(UVec2::new(x, y))].name;
        assert_eq!([name(900, 600), name(2560, 1440)], ["Quality", "Quality"]);
        assert_eq!(name(3840, 2160), "Performance");
        assert_eq!(name(7680, 4320), "Ultra Performance");
    }
}
