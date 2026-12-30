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
pub mod game;
mod gfx;
mod gpu;
mod icons;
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
/// What `use maximus::prelude::*` brings into a game.
pub use game::prelude;
#[doc(hidden)]
pub use {bevy_ecs, serde};

// So that the derives of `maximus_macros` also work in here, where they say `::maximus`.
extern crate self as maximus;
