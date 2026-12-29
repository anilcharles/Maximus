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

## Code

| File | Purpose |
|---|---|
| `src/main.rs` | Window, input and main loop |
| `src/camera.rs` | Fly camera |
| `src/mesh.rs` | Cube and ground shapes |
| `src/renderer.rs` | Drawing with `wgpu` |
| `src/shader.wgsl` | Lighting and fog |

## Next steps

- [ ] Textures and shadows
- [ ] Loading 3D models
- [ ] Physics and sound
- [ ] A small trench level to walk through
