//! The icon of Maximus in the Dock or the taskbar, however it was started.

use image::{RgbaImage, imageops};
use winit::window::Window;

/// Of the picture that is shown.
const SIZE: u32 = if cfg!(target_os = "macos") { 512 } else { 256 };

/// Icons on a Mac have empty space around them, or they look larger than the others in the Dock.
const LOGO: u32 = if cfg!(target_os = "macos") { 412 } else { SIZE };

pub fn picture() -> RgbaImage {
    let logo = image::load_from_memory(include_bytes!("../assets/logo.png"))
        .expect("the logo is a picture")
        .into_rgba8();
    let logo = imageops::resize(&logo, LOGO, LOGO, imageops::FilterType::Triangle);
    let mut picture = RgbaImage::new(SIZE, SIZE);
    let edge = i64::from((SIZE - LOGO) / 2);
    imageops::replace(&mut picture, &logo, edge, edge);
    picture
}

/// Maximus.app brings its own icon. A program without an app around it would be shown as "exec".
#[cfg(target_os = "macos")]
pub fn show(_: &Window) {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::{NSBundle, NSData};

    if NSBundle::mainBundle().bundleIdentifier().is_some() {
        return;
    }
    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let mut file = std::io::Cursor::new(Vec::new());
    if let Err(error) = picture().write_to(&mut file, image::ImageFormat::Png) {
        log::warn!("could not make the icon: {error}");
        return;
    }
    let data = NSData::with_bytes(file.get_ref());
    let image = NSImage::initWithData(NSImage::alloc(), &data);
    // SAFETY: it is a valid image, and this is the main thread.
    unsafe {
        NSApplication::sharedApplication(main_thread).setApplicationIconImage(image.as_deref());
    }
}

/// On Wayland, the icon comes from the desktop instead, and this does nothing.
#[cfg(not(target_os = "macos"))]
pub fn show(window: &Window) {
    show_icon(window, icon());
}

/// Another picture, for a game. On a Mac, the app around it has it already.
pub fn show_picture(window: &Window, picture: RgbaImage) {
    if cfg!(target_os = "macos") {
        return;
    }
    let small = imageops::resize(&picture, 256, 256, imageops::FilterType::CatmullRom);
    match winit::window::Icon::from_rgba(small.into_raw(), 256, 256) {
        Ok(icon) => show_icon(window, Some(icon)),
        Err(error) => log::warn!("could not show the icon: {error}"),
    }
}

fn show_icon(window: &Window, icon: Option<winit::window::Icon>) {
    // Windows has a small one for the title bar and a large one for the taskbar.
    #[cfg(windows)]
    winit::platform::windows::WindowExtWindows::set_taskbar_icon(window, icon.clone());
    window.set_window_icon(icon);
}

/// As a file, for the lists of programs on Linux.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn save(path: &std::path::Path) -> image::ImageResult<()> {
    picture().save_with_format(path, image::ImageFormat::Png)
}

#[cfg(not(target_os = "macos"))]
pub fn icon() -> Option<winit::window::Icon> {
    winit::window::Icon::from_rgba(picture().into_raw(), SIZE, SIZE)
        .inspect_err(|error| log::warn!("could not make the icon: {error}"))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_is_the_logo_in_the_middle() {
        let picture = picture();
        assert_eq!(picture.dimensions(), (SIZE, SIZE));
        assert_eq!(picture.get_pixel(0, 0)[3], 0);
        assert_eq!(picture.get_pixel(SIZE / 2, SIZE / 4)[3], 255);
    }
}
