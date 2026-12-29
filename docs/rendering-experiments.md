# Rendering experiments

Which techniques give Maximus the best picture for the least cost, measured in the engine.

**Status: the foundations, the four test scenes and the path-traced reference are done. The
techniques come next, in the order below.**

Targets, on a Mac with an M1 Max at 2560×1440: 16.6 ms per frame, with at most 4 ms for global
illumination (GI) and reflections.

## The engine today

| | |
|---|---|
| Language | Rust |
| Graphics API | wgpu 31, which uses Metal on macOS |
| Shaders | WGSL |
| Renderer | Deferred: a G-buffer (color, normal, roughness, motion, depth), lighting in a compute pass to HDR color, then tone mapping |
| Lighting | One sun, lamps, an even sky light and fog. Nothing casts a shadow |
| Scenes | A demo and four test scenes, all built in code |

The first version was a forward renderer with 4× MSAA. The deferred one has no antialiasing until
temporal upscaling is added, so edges are rougher than before for now.

What the experiments need:

| Needed | Where |
|---|---|
| Speed: fixed camera path, warm-up, repeated runs, average and 99th percentile, each pass | `maximus --bench` |
| Quality: distance from the reference | `maximus --bench`, built with `--features flip` |
| GPU memory, on macOS the total Metal reports for the program | `maximus --bench` |
| The path-traced reference | `maximus --reference` |
| Hardware feature report | `maximus --gpu-info` |
| Switching techniques | `--with default-sky` on the command line, number keys in the window |

## Test scenes

| Scene | Contents | What it tests |
|---|---|---|
| `indoor` | Two rooms, a red wall, a window, a moving lamp | Indirect light, color bleeding, light leaking into the dark second room |
| `outdoor` | 25,909 objects, 5.8 million triangles: trees, grass and rocks while the sun goes down | Shadows, foliage |
| `night` | 160 lamps between houses, a quarter of them moving | Many lights |
| `stress` | 11,910 objects, 75 million triangles, high walls that hide most of them | Culling and LOD |

Every scene runs for 10 seconds along a fixed path. Pictures are compared at frames 90, 270 and
450, each drawn after the 60 frames before it, so that techniques that reuse earlier frames are
judged in motion.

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
| `nv-flip` 0.2.0 (FLIP) | MIT, Apache-2.0 or Zlib | In use, to compare pictures. Optional, because it needs a C++ compiler |
| [Khronos PBR Neutral](https://github.com/KhronosGroup/ToneMapping) tone mapper | Apache-2.0 | In use, rewritten in WGSL |
| `png` 0.18 | MIT or Apache-2.0 | In use, for benchmark pictures |
| `objc2-metal` 0.3 | Zlib, Apache-2.0 or MIT | In use on macOS, to read GPU memory |

No Unreal Engine source code is used.

## Test order

Foundations first, then techniques that others depend on, then the most complex.

1. **Foundations.** Done.
2. **Test scenes and the reference.** Done.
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

- `cargo run --release --features flip -- --bench` draws at 2560×1440 to a texture, so the screen's
  refresh rate has no effect.
- Each run has 120 warm-up frames and 600 measured frames. Runs are repeated, up to 10 times, until
  the fastest 3 agree within 5%. If they never do, the result is marked as unsteady. Without this,
  another program using the graphics card made the same scene look up to 6 times slower.
- When several sets of techniques are measured, their runs take turns.
- Each frame waits for the one before it, so GPU times don't overlap. A very light scene may
  therefore run the graphics card below full speed, which makes its times look longer.
- GPU time is from the start of the first pass to the end of the last. Checked against a clock on
  the processor: the whole frame always took slightly longer than its GPU time, as it should.
- Passes can overlap on this chip, so the times of single passes don't add up. The cost of a
  technique is the difference in the whole frame with it on and off.
- CPU time covers recording and submitting a frame, not waiting for the graphics card.
- FLIP is 0 for the same picture and 1 for the most different. It is the average of three frames.
- The reference shares the engine's materials, lights, sky and fog, so differences come from the
  techniques. It follows up to 8 bounces.
- Before measuring, plug the Mac in, turn off Low Power Mode and close other apps.

## Known problems

- Glowing objects are seen but light nothing. The lamp inside them does that, in the reference too.
- Leaves and grass let no light through, in the reference too.
- Materials have no textures yet.
- The sun's shadow is slightly soft in the reference, as the real sun's is.
