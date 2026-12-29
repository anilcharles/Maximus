<p align="center"><img src="assets/logo.svg" width="160" alt="Maximus logo"></p>

# Maximus

A small 3D game engine written in Rust. It is at a very early stage: it opens a
window and draws a lit, spinning cube that you can fly around.

![A lit orange cube floating above the ground](assets/screenshot.png)

## Run it

Install [Rust](https://rustup.rs), then:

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

## Measure it

```bash
cargo run --release -- --gpu-info   # what the graphics card supports
cargo run --release -- --bench      # frame times, saved in target/bench
```

Which rendering techniques are being tested, and the results so far:
[docs/rendering-experiments.md](docs/rendering-experiments.md).

## Code

| File | Purpose |
|---|---|
| `src/main.rs` | Window, input and main loop |
| `src/camera.rs` | Fly camera |
| `src/mesh.rs` | Cube and ground shapes |
| `src/gpu.rs` | Connecting to the graphics card and listing its features |
| `src/renderer.rs` | Drawing the scene with `wgpu` |
| `src/window_target.rs` | Showing frames in the window |
| `src/bench.rs` | Benchmark |
| `src/shader.wgsl` | Lighting and fog |

## Next steps

- [ ] Textures and shadows
- [ ] Loading 3D models
- [ ] Physics and sound
- [ ] A small trench level to walk through
