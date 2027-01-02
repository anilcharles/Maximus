//! Starting on Windows. A program with a window of its own gets no black one for text there, so it
//! has to ask for the one it was started from.

use std::ffi::c_void;

use crate::{app_icon, install};
use winit::{
    monitor::MonitorHandle,
    platform::windows::WindowAttributesExtWindows,
    window::{Theme, WindowAttributes},
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn AttachConsole(process: u32) -> i32;
    fn GetStdHandle(which: u32) -> *mut c_void;
}

const OUTPUT: u32 = -11_i32 as u32;
const ERRORS: u32 = -12_i32 as u32;
const PARENT: u32 = u32::MAX;

fn has_output() -> bool {
    [OUTPUT, ERRORS].into_iter().any(|which| {
        // SAFETY: only asks for a number.
        let handle = unsafe { GetStdHandle(which) };
        !handle.is_null() && handle.addr() != usize::MAX
    })
}

/// Lets text be read where Maximus was started. Without such a place, the reason why it ends is shown
/// in a window. An editor that only was started there stays apart: otherwise Ctrl+C would end it.
pub fn prepare() {
    let is_for_text = std::env::args_os().len() > 1 || std::env::var_os("RUST_LOG").is_some();
    // What already goes into a file or another program stays as it is.
    // SAFETY: changes only where text goes, and no other thread runs yet.
    if has_output() || is_for_text && unsafe { AttachConsole(PARENT) } != 0 {
        return;
    }
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |why| {
        usual(why);
        // Maximus goes on without its other threads.
        if std::thread::current().name() == Some("main") {
            let text = why.payload_as_str().unwrap_or("unknown reason");
            say(&format!("{} has to close: {text}", name()));
        }
    }));
}

/// Windows opens a window as large as it is told, even if half of it is outside of the screen. So on a
/// small screen it fills all of it. And its title bar is white unless it says that it is dark.
pub fn fit(window: WindowAttributes, screen: Option<MonitorHandle>) -> WindowAttributes {
    /// With the title bar, the taskbar, and some space at the left and above.
    const NEEDED: [f64; 2] = [1580.0, 1040.0];
    let is_small = screen.is_some_and(|screen| {
        let size = screen.size().to_logical::<f64>(screen.scale_factor());
        size.width < NEEDED[0] || size.height < NEEDED[1]
    });
    // The taskbar asks for it right away, and not again if the first frame takes long.
    let icon = app_icon::icon();
    window
        .with_window_icon(icon.clone())
        .with_taskbar_icon(icon)
        .with_theme(Some(Theme::Dark))
        .with_maximized(is_small)
}

/// What this program is called. An exported game isn't called Maximus.
fn name() -> String {
    let program = std::env::current_exe().ok();
    let program = program.filter(|_| crate::player::files().is_some());
    let name = program.as_deref().and_then(std::path::Path::file_stem);
    name.map_or("Maximus".into(), |name| name.to_string_lossy().into())
}

/// Shows why Maximus ends, if there is no other place for it.
pub fn say(text: &str) {
    // An update waits until a version that doesn't start ends, to put the one before back.
    if !has_output() && std::env::var_os(install::STARTS).is_none() {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(name())
            .set_description(text)
            .show();
    }
}
