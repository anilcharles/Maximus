//! Maximus: a small 3D game engine.

mod animation;
mod app;
mod bench;
mod camera;
mod document;
mod editor;
mod editor_ui;
mod editor_windows;
mod frame_timer;
mod gfx;
mod gpu;
mod icons;
mod long_run;
mod mesh;
mod model;
mod path_settings;
mod picture;
mod preferences;
mod profiler;
mod random;
mod reference;
mod renderer;
mod scene;
mod scene_data;
mod scene_file;
mod scenes;
mod settings;
mod shadows;
mod simulation;
mod timeline;
mod ui_painter;
mod upscaler;
mod visibility;
mod widgets;
mod window_target;

pub use app::run;
