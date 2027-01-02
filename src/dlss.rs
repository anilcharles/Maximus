//! NVIDIA's DLSS: makes a small picture large, and makes up pictures between those that are drawn.
//!
//! Only in programs built with `--features dlss`, because NVIDIA's license does not fit an
//! open-source project: see get-dlss.sh. Everywhere else, and on graphics cards that can't do it,
//! there is no `Dlss`, and upscaler.rs does the upscaling.
//!
//! Made-up pictures cost little time, but show nothing new: between two drawn pictures, things are
//! put where they probably were. The newer of the two has to wait for that, so what one does is seen
//! a little later than without them.

use glam::{Mat4, UVec2};

use crate::camera::Camera;

/// Whether this program was built with DLSS. Otherwise, it says nothing about it.
pub const IS_BUILT_IN: bool = cfg!(all(feature = "dlss", not(target_os = "macos")));
/// Why it can't be switched on.
pub const NEEDED: &str = "This needs a GeForce RTX graphics card from NVIDIA, with Vulkan.";
/// The same for made-up pictures.
pub const NEEDED_FOR_FRAMES: &str = "This needs a GeForce RTX 40 or 50 graphics card.";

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

/// What is needed to make up pictures between the last one and this.
#[cfg_attr(
    not(all(feature = "dlss", not(target_os = "macos"))),
    expect(dead_code, reason = "only DLSS reads it")
)]
pub struct Between<'a> {
    /// The finished picture.
    pub shown: &'a wgpu::TextureView,
    /// As for upscaling, at the size that was drawn.
    pub depth: &'a wgpu::TextureView,
    pub motion: &'a wgpu::TextureView,
    pub moved: &'a Moved,
}

/// How the camera moved since the last picture.
#[derive(Clone)]
#[cfg_attr(
    not(all(feature = "dlss", not(target_os = "macos"))),
    expect(dead_code, reason = "only DLSS reads it")
)]
pub struct Moved {
    pub camera: Camera,
    pub aspect: f32,
    /// Where things were seen before, without the jitter of upscaling.
    pub before: Mat4,
    /// True if the last picture showed something else.
    pub reset: bool,
    /// True if it showed the same.
    pub still: bool,
}

#[cfg(all(feature = "dlss", not(target_os = "macos")))]
pub use ngx::{Dlss, Generator, Scaler};

#[cfg(all(feature = "dlss", not(target_os = "macos")))]
mod ngx;

#[cfg(not(all(feature = "dlss", not(target_os = "macos"))))]
pub use missing::{Dlss, Generator, Scaler};

/// Stands in for all of it. None of these can be made.
#[cfg(not(all(feature = "dlss", not(target_os = "macos"))))]
mod missing {
    use std::convert::Infallible;

    use glam::UVec2;

    use super::Between;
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

        pub fn most_frames(&self) -> u32 {
            match self.0 {}
        }

        pub fn scaler(&self, _: &wgpu::Queue, _: UVec2, _: usize) -> Option<Scaler> {
            match self.0 {}
        }

        pub fn generator(&self, _: &wgpu::Queue, _: [UVec2; 2]) -> Option<Generator> {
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

    pub struct Generator(Infallible);

    impl Generator {
        pub fn draw(&mut self, _: &wgpu::Queue, _: &Between, _: u32, _: u32) -> bool {
            match self.0 {}
        }

        pub fn picture(&self) -> &wgpu::TextureView {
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
