//! Gives the program for Windows its icon, and what its properties say.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/logo.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/logo.ico")
        .set("ProductName", "Maximus")
        .set("FileDescription", "Maximus")
        .compile()
        .expect("the resource compiler comes with Visual Studio");
}
