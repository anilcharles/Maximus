# Status

What Maximus was made of, what worked and what was missing, at the start of milestone 1
(30 December 2026, commit `4722d01`). What has been built since is in [RESULTS.md](RESULTS.md).

## In short

Maximus is a working engine, not an empty project. It has an editor, a deferred renderer whose work is
mostly decided on the graphics card, path tracing, and a benchmark. Milestone 1 adds to it and rewrites nothing.

| | |
|---|---|
| Language | Rust, edition 2024. About 15,600 lines, and 1,400 lines of WGSL shaders |
| Graphics | `wgpu` 31: Metal on macOS, Vulkan or DirectX 12 on Windows, Vulkan on Linux |
| Window and interface | `winit` 0.30 and `egui` 0.38 |
| Mathematics | `glam` 0.34 |
| Models | `gltf` 1.4 for reading, `meshopt` 0.7 for simpler versions |
| Scene files | `serde_json`: readable JSON with a version number |
| Upscaling | MetalFX through `objc2-metal-fx`, only on macOS |
| ECS | None |
| Job system | None. Everything on the processor runs on one thread |

## What works

- **Editor:** building, lighting and animating scenes, undo, saving, importing glTF models, and Play.
- **Renderer:** a G-buffer, then lighting in one compute pass, then upscaling and tone mapping. Culling
  and the choice of detail run on the graphics card.
- **Light:** the sun with cascaded shadows, many lamps in clusters, an even sky, ambient occlusion.
- **Path tracing:** for the editor, and as the reference that other techniques are compared with.
- **Measuring:** `--bench` times every pass at 2560×1440 and compares pictures with the reference.
- **Tests:** 74 pass. Three more need a graphics card.

## What is missing for milestone 1

| Step | Today | Missing |
|---|---|---|
| 1. Frame timer | `--bench` gives averages, after waiting for each frame | A time for every single frame, in a file, without waiting |
| 2. ECS and jobs | Objects are a list. Where they are is calculated from the time, inside the renderer's own update | An ECS, systems on several cores, and a renderer that only gets a copy |
| 3. Demo scene | `demo` is a cube outdoors. `indoor` has a window | A closed room with one moving lamp, as a text file |
| 4. Direct light and shadows | Shadows for the sun only | **Lamps cast no shadows.** In a closed room that is every shadow |
| 5. and 6. Bounced light | None in real time. The sky lights rooms as if they had no roof | Both methods, and an interface to swap them |
| 7. Preparing pipelines | Made when a renderer is made. That happens again for each scene with other meshes. Path tracing compiles when it is first chosen | Making them once, at startup, and a check that none is made later |
| 8. Commands | `--bench`, `--reference`, `--gpu-info` | The demo, checking a scene file, and a picture of a scene without path tracing |

## Things to know

- The M1 Max has no ray tracing hardware. `wgpu` offers ray queries there, but they run in software and
  need an experimental feature. The new lighting must not depend on them.
- Issue [#18](https://github.com/anilcharles/Maximus/issues/18) asks for probes kept up to date by ray
  queries. Milestone 1 rules out ray tracing hardware, so its probes trace rays in an ordinary
  compute shader instead.
- `unsafe` is used in five places: turning on ray queries, reading Metal's memory use, and three calls
  to MetalFX. Each has a comment. The two in `gpu.rs` and three in `upscaler.rs` all call a graphics
  driver, which Miri can't run.
- MetalFX is also what smooths edges. On Windows and Linux edges stay jagged.
- The targets are for an M1 Max. Times from any other machine say nothing about them.

## Plan

1. **Frame timer.** Timers read back a few frames later, so measuring never holds up a frame.
2. **ECS and jobs.** `bevy_ecs`, whose schedule spreads systems over all cores. After each update a plain
   copy goes to the renderer. The editor and path tracing keep working from the same scenes.
3. **Room.** A scene file that the editor can open as well.
4. **Lamp shadows.** Six views around a lamp, drawn with the culling that is there.
5. **Method A, probes.** A grid of points that trace rays through a tree of boxes (BVH) in a compute shader.
6. **Method B, screen space.** Rays through the depth of the picture, smoothed over time. Radiance
   cascades in 3D need more memory and rays than probes for the same room, so they come later, if at all.
7. **Pipelines at startup**, with a counter that shows if one is made during play.
8. **Commands**, then a 10-minute run of both methods on the M1 Max, and [RESULTS.md](RESULTS.md).
