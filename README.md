<div align="center">

<img src="assets/logo.svg" width="112" alt="">

# Maximus

**A small 3D game engine in Rust that measures its own picture.**

![A forest clearing with tall grass, drawn by Maximus, with the shadows of the trees across it](docs/images/hero.jpg)

[![Website](https://img.shields.io/badge/Website-FF7A00?style=for-the-badge)](https://anilcharles.github.io/Maximus/)
[![Docs](https://img.shields.io/badge/Docs-D95300?style=for-the-badge)](https://anilcharles.github.io/Maximus/docs/)
[![Results](https://img.shields.io/badge/Results-FFA033?style=for-the-badge)](https://anilcharles.github.io/Maximus/rendering/)
[![CI](https://img.shields.io/github/actions/workflow/status/anilcharles/Maximus/ci.yml?branch=main&style=for-the-badge&label=CI)](https://github.com/anilcharles/Maximus/actions/workflows/ci.yml?query=branch%3Amain)
[![Rust](https://img.shields.io/badge/Rust-2024-15161A?style=for-the-badge&logo=rust)](https://rustup.rs)
[![macOS, Windows, Linux](https://img.shields.io/badge/macOS_%7C_Windows_%7C_Linux-555555?style=for-the-badge)](CONTRIBUTING.md)

</div>

Maximus is at an early stage. You can fly through a demo and four test scenes with shadows, ambient
occlusion, many lights, automatic detail and upscaling. A rendering technique stays only after it is
measured: how long it takes, and how close it brings the picture to a path-traced one.

## Run it

Install [Rust](https://rustup.rs) and a C++ compiler, then:

```bash
cargo run --release
```

This opens the demo, a spinning cube. For a larger scene, add for example `-- --scene outdoor`.

<img src="assets/screenshot.png" width="480" alt="An orange cube floating above the ground and casting a shadow">

## Controls

| Input | Action |
|---|---|
| Left click | Capture the mouse |
| Mouse | Look around |
| W A S D | Move |
| Space / Left Shift | Up / down |
| E (hold) | Move faster |
| Esc | Release the mouse |
| P | Next preset: low, medium, high, ultra |
| 1 to 9 | Switch a technique on or off, in the order `--help` lists them |

## Presets

High is the default. Start with another one with `cargo run --release -- --with ultra`.

| Preset | Drawn at | Ambient occlusion | Slowest scene on an M1 Max, at 2560×1440 |
|---|---|---|---|
| Low | 50% | no | 7.3 ms |
| Medium | 50% | yes | 8.3 ms |
| High | 67% | yes | 9.9 ms |
| Ultra | 100% | yes | 14.7 ms |

Upscaling uses MetalFX, so on Windows and Linux every preset draws at 100%.

## Measure it

```bash
cargo run --release -- --gpu-info   # what the graphics card supports
cargo run --release -- --scene night  # look around in another scene
cargo run --release --features flip -- --reference  # make the path-traced pictures
cargo run --release --features flip -- --bench      # speed, and distance from those pictures
```

The scenes are `demo`, `indoor`, `outdoor`, `night` and `stress`. `--help` lists every option
and technique.

Which rendering techniques are being tested, and the results so far:
[docs/rendering-experiments.md](docs/rendering-experiments.md).

## Code

| File | Purpose |
|---|---|
| `src/main.rs` | Window, input and main loop |
| `src/camera.rs` | Fly camera |
| `src/mesh.rs` | Shapes, from cubes to trees |
| `src/random.rs` | Repeatable random numbers |
| `src/scene.rs` | What a scene is made of |
| `src/scenes.rs` | The demo and the test scenes |
| `src/scene_data.rs` | A scene's data on the graphics card |
| `src/gpu.rs` | Connecting to the graphics card and listing its features |
| `src/gfx.rs` | Short ways to create `wgpu` things |
| `src/settings.rs` | Which techniques are on |
| `src/renderer.rs` | Drawing the scene with `wgpu` |
| `src/visibility.rs` | Choosing what to draw, on the graphics card |
| `src/shadows.rs` | The sun's shadow |
| `src/upscaler.rs` | Drawing small and upscaling with MetalFX |
| `src/window_target.rs` | Showing frames in the window |
| `src/bench.rs` | Benchmark |
| `src/profiler.rs` | Timing each pass on the graphics card |
| `src/reference.rs` | Path-traced pictures to compare with |
| `src/picture.rs` | Saving and comparing pictures |
| `src/shaders` | What runs on the graphics card |
| `site` | The website |

## Contributing

How to build, test and release: [CONTRIBUTING.md](CONTRIBUTING.md).

## Next steps

- [ ] Light that bounces, and shadows for lamps
- [ ] Textures
- [ ] Loading 3D models
- [ ] Physics and sound
- [ ] A small trench level to walk through
