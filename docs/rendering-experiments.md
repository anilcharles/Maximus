# Rendering experiments

Which techniques give Maximus the best picture for the least cost, measured in the engine.

**Status: the inspection is done and checked on the Mac. No technique has been built or measured yet.**

Targets, on a Mac with an M1 Max at 2560×1440: 16.6 ms per frame, with at most 4 ms for global
illumination (GI) and reflections.

## The engine today

| | |
|---|---|
| Language | Rust |
| Graphics API | wgpu 31, which uses Metal on macOS |
| Shaders | WGSL |
| Renderer | One forward pass, 4× MSAA, drawing straight to the screen's format |
| Lighting | One sun, a constant sky light and fog |
| Scene | One cube and a flat ground, two draw calls |

None of the candidate techniques exists yet. What the experiments need:

| Needed | State |
|---|---|
| GPU timers | Added: `maximus --bench` |
| Drawing without a window, at a fixed 1440p | Added: `maximus --bench` |
| Fixed camera path, warm-up, 3 runs, average and 99th percentile | Added: `maximus --bench` |
| GPU memory | Added. On macOS, the total Metal reports for the program |
| Hardware feature report | Added: `maximus --gpu-info` |
| Depth buffer that later passes can read | Missing. The current one is multisampled and thrown away |
| HDR color and tone mapping | Missing |
| Motion vectors | Missing |
| Compute passes | Missing |
| Many objects, materials and lights | Missing |
| The four test scenes | Missing |
| Path-traced reference, and FLIP or SSIM | Missing |

## What the M1 Max supports

Confirmed with `maximus --gpu-info` on the Mac (macOS 27.4, wgpu 31), on 29 December 2026.

| Feature | M1 Max | Effect |
|---|---|---|
| 64-bit atomics | No. They need Apple8 (M2) or newer | Nanite's usual software rasterizer can't be used as published |
| Ray queries | Reported on macOS 15 or newer, but **the chip has no ray tracing hardware**, so they run in software | The flag must never be read as "has hardware ray tracing" |
| Bindless textures, subgroups, 16-bit floats, 32-bit texture atomics | Yes | GPU-driven rendering and compute passes are possible |
| Indirect draws with a first instance | Yes | The GPU can choose which objects are drawn |
| Multi-draw with a GPU count | No | GPU-driven rendering needs one indirect draw per mesh, recorded by the CPU |
| Mesh shaders | Reported | Virtualized geometry could use them. Not tried |
| Timers at pass boundaries | Yes | Every pass can be timed |
| Timers inside a pass | No | A single draw can't be timed, only a whole pass |
| Variable rate shading | wgpu 31's Metal backend has no support | Needs Metal calls outside wgpu, or lower-resolution passes instead |

## Libraries

| Library | License | Finding |
|---|---|---|
| `objc2-metal-fx` 0.3.2 (MetalFX) | Zlib, Apache-2.0 or MIT | Uses the same `objc2-metal` 0.3 as wgpu 31, so it can probably share wgpu's textures. Not tried |
| `wgpu-ffx` 0.1.0 (FSR 3 upscaler) | MIT | Needs wgpu 29, and Maximus uses 31. Its authors call it experimental. Needs a port, or a wait for an update |
| `nv-flip` 0.2.0 (FLIP) | MIT, Apache-2.0 or Zlib | Candidate for comparing pictures with the reference. Not tried |
| `png` 0.18 | MIT or Apache-2.0 | In use, for benchmark pictures |
| `objc2-metal` 0.3 | Zlib, Apache-2.0 or MIT | In use on macOS, to read GPU memory |

No Unreal Engine source code is used.

## Test order

Foundations first, then techniques that others depend on, then the most complex.

1. **Foundations:** HDR color, readable depth, motion vectors, compute passes, runtime toggles,
   and a scene with many objects, materials and lights.
2. **Test scenes and the reference:** the four scenes with fixed camera paths, an offline path
   tracer, and FLIP.
3. **Cascaded shadow maps**, the baseline for shadows.
4. **GPU-driven rendering, occlusion culling and LOD**, in the 10,000-object scene. Then impostors.
5. **Clustered lighting**, in the 100-light scene. Then stochastic many-light sampling against it.
6. **GTAO.**
7. **Temporal upscaling** with MetalFX. Early, because it lowers the cost of everything after it.
8. **Baked probes**, then a **shared distance field**, then **DDGI**, **SDFGI** and **hybrid GI** on it.
9. **Screen-space reflections**, falling back to the probes.
10. **Shader precompilation, ECS, world streaming, virtual texturing.** These need larger content
    than the engine can load today.
11. **Variable rate shading**, if step 7 leaves a reason for it.
12. **Last: virtual shadow maps, Lumen-style GI, virtualized geometry.** Virtualized geometry needs
    a design without 64-bit atomics on the M1 Max.
13. **The winners together**, then the presets.

## Results

| Technique | Quality score | GPU ms | CPU ms | Memory | Verdict |
|---|---|---|---|---|---|
| Demo scene (one cube), before any change | no reference yet | 0.12 to 0.20 | 0.08 to 0.15 | 131 MiB | starting point |

The range is the averages of the 3 runs, on AC power. The scene is so light that the runs differ by
up to 70%, so small differences at this level mean nothing.

## How it is measured

- `cargo run --release -- --bench` draws at 2560×1440 to a texture, so the screen's refresh rate
  has no effect.
- Each of 3 runs has 120 warm-up frames and 600 measured frames.
- Each frame waits for the one before it, so GPU times don't overlap. A very light scene may
  therefore run the graphics card below full speed, which makes its times look longer.
- CPU time covers recording and submitting a frame, not waiting for the graphics card.
- Before measuring, plug the Mac in, turn off Low Power Mode and close other apps.

## Known problems

- The benchmark measures the engine's demo scene, not the four test scenes, which don't exist yet.
- Only the whole frame is timed. Timing each pass comes with the first technique that adds one.
