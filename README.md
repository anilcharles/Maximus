<p align="center"><img src="assets/logo.svg" width="160" alt="Maximus logo"></p>

# Maximus

A small 3D game engine written in Rust. It is at a very early stage: it opens a
window and draws a lit, spinning cube that you can fly around. Larger test scenes show its shadows,
ambient occlusion, many lights and automatic detail.

![An orange cube floating above the ground and casting a shadow](assets/screenshot.png)

## Run it

Install [Rust](https://rustup.rs) and a C++ compiler, then:

```bash
cargo run --release
```

## Controls

| Input | Action |
|---|---|
| Left click | Capture the mouse |
| Mouse | Look around |
| W A S D | Move |
| Space / Left Shift | Up / down |
| E (hold) | Move faster |
| Esc | Release the mouse |
| 1 to 9 | Switch a technique on or off, in the order `--help` lists them |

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

## Next steps

- [ ] Light that bounces, and shadows for lamps
- [ ] Textures
- [ ] Loading 3D models
- [ ] Physics and sound
- [ ] A small trench level to walk through
