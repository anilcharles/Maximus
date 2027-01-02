# Rendering experiments

Which techniques give Maximus the best picture for the least cost, measured in the engine.

**Status: steps 1 to 7 of the test order are done, and DDGI from step 8. Every realtime setting but lamps, sky, simple leaves, show clusters and hierarchical instancing was timed on the M1 Max, see "What every setting costs", and voxel trees under "Voxel trees". Decals, water
and particles are built, but their speed is not measured yet.**

Targets, on a Mac with an M1 Max at 2560×1440: 16.6 ms per frame, with at most 4 ms for global
illumination (GI) and reflections.

## The engine today

| | |
|---|---|
| Language | Rust |
| Graphics API | wgpu 31, which uses Metal on macOS |
| Shaders | WGSL |
| Renderer | Deferred: a G-buffer (color, normal, roughness, motion, depth, and emitted light, varnish and the like if a material has some), lighting in a compute pass to HDR color, water, particles, see-through materials, upscaling with MetalFX on a Mac and a shader of our own elsewhere, then tone mapping with the scene's look: glow, tones and colors. Depth of field, motion blur and automatic exposure can be switched on |
| Lighting | One sun with cascaded shadows, lamps with shadows for the two strongest, light from the sky with ambient occlusion, bounced light from demand-driven probes (High, Ultra and Cinematic), and fog. Fog that light shines through, clouds, screen-space reflections, reflections by rays of what is not in the picture, shadows for every lamp (Many Lights), contact shadows, subsurface scattering and virtual shadow maps for the sun can be switched on. Scenes made in the editor can also have haze around the sun, leaf translucency and a sky that follows the sun as on a clear day, which the test scenes don't use |
| Geometry | Terrain carved by water and shaped by hand. The graphics card picks what each view draws, and how detailed. Impostors for distant objects, voxels for distant leaves, simple leaves for light rays, trees drawn from copies of their twigs, streaming of detailed meshes and occlusion culling can be switched on |
| Scenes | A demo and four test scenes built in code, and scenes made in the editor, which can have glTF and FBX models and materials made of nodes |

The first version was a forward renderer with 4× MSAA. Upscaling now does the
antialiasing: MetalFX on a Mac, and a shader of our own everywhere else. Who builds it
themselves can have [NVIDIA DLSS](#nvidia-dlss) too.

What the experiments need:

| Needed | Where |
|---|---|
| Speed: fixed camera path, warm-up, repeated runs, average and 99th percentile, each pass, frames a second | `maximus --bench` |
| Quality: distance from the reference | `maximus --bench`, built with `--features flip` |
| GPU memory, on macOS the total Metal reports for the program | `maximus --bench` |
| The path-traced reference | `maximus --reference` |
| Hardware feature report | `maximus --gpu-info` |
| Switching techniques | `--with high-sky` on the command line, the Render tab beside the Inspector, or the number keys and P in the full window |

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
| 64-bit atomics | No. They need Apple8 (M2) or newer | Virtualized geometry can't draw tiny triangles with a compute shader there, [as it does elsewhere](virtualized-geometry.md#how-it-works) |
| Ray queries | Reported on macOS 15 or newer, but **the chip has no ray tracing hardware**, so they run in software | The flag must never be read as "has hardware ray tracing" |
| Bindless textures, subgroups, 16-bit floats, 32-bit texture atomics | Yes | GPU-driven rendering and compute passes are possible |
| Indirect draws with a first instance | Yes | The GPU can choose which objects are drawn |
| Multi-draw with a GPU count | No | GPU-driven rendering needs one indirect draw per mesh, recorded by the CPU. For meshes with up to 8 objects, the CPU leaves out those that no view can need |
| Block compression (BC7) | Expected, because [Apple](https://developer.apple.com/metal/capabilities/) lists it for every Mac with its own chips, but not confirmed with `--gpu-info` yet | Textures take a quarter of the memory |
| Mesh shaders | Reported | Of little use for virtualized geometry: no indirect draws of them before M3. It uses ordinary draws, see [virtualized geometry](virtualized-geometry.md) |
| Timers at pass boundaries | Yes | Every pass can be timed |
| Timers inside a pass | No | A single draw can't be timed, only a whole pass |
| Variable rate shading | wgpu 31's Metal backend has no support | Needs Metal calls outside wgpu, or lower-resolution passes instead |

## Libraries

| Library | License | Finding |
|---|---|---|
| `objc2-metal-fx` 0.3.2 (MetalFX) | Zlib, Apache-2.0 or MIT | In use on macOS. It shares wgpu's textures. Its commands need an encoder of their own, submitted between wgpu's |
| `wgpu-ffx` 0.1.0 (FSR 3 upscaler) | MIT | Needs wgpu 29, and Maximus uses 31. Its authors call it experimental. Needs a port, or a wait for an update |
| `dlss_wgpu` 7.0 (NVIDIA DLSS 310.9) | MIT or Apache-2.0, but DLSS itself has [NVIDIA's license](https://github.com/NVIDIA/DLSS/blob/main/LICENSE.txt), which is not open source | Optional, on Linux and Windows. `get-dlss.sh` downloads DLSS. Never in a release, see [NVIDIA DLSS](#nvidia-dlss) |
| `gltf` 1.4 | MIT or Apache-2.0 | In use, to read models. `image` 0.25, which it uses too, resizes their textures and reads the PNG and JPEG images of materials and the images of FBX files |
| `ufbx` 0.11 (ufbx, in C) | MIT or public domain | In use, to read FBX models. It is compiled with the engine |
| `exr` 1 | BSD-3-Clause | In use, to read EXR images with a single channel beside FBX files |
| [Open Image Denoise](https://github.com/RenderKit/oidn) 2.5.1 | Apache-2.0 | In use, for path-traced pictures that stand still. Downloaded by `get-denoiser.sh`, and opened with `libloading` 0.8 (ISC) while the program runs. `half` 2.7 (MIT or Apache-2.0) reads its numbers |
| [lavapipe](https://docs.mesa3d.org/drivers/llvmpipe.html), a part of Mesa, with LLVM | MIT, and Apache-2.0 with exceptions for LLVM | In use, to follow light on the processor of a Mac or on Linux. `ash` 0.38 (MIT or Apache-2.0) opens it. `get-cpu-renderer.sh` downloads it for a Mac, as Homebrew builds it |
| [DirectX Shader Compiler](https://github.com/microsoft/DirectXShaderCompiler) 1.9 | MIT and the University of Illinois license | In use on Windows, for graphics cards without Vulkan and to follow light on the processor: the compiler that comes with Windows knows no ray queries. Downloaded by `get-cpu-renderer.sh` |
| [Steam Audio](https://github.com/ValveSoftware/steam-audio) 4.8.1 | Apache-2.0 | In use, for binaural sound and sounds that come back from walls. Downloaded by `get-steam-audio.sh`, and opened with `libloading` while the program runs |
| `intel_tex_2` 0.5 (Intel's ISPC texture compressor) | MIT or Apache-2.0 | In use, to compress textures to BC7. Contains compiled code for each platform. `block_compression` 0.11, all in Rust, gave the same quality but took about 10 times as long |
| `bcdec_rs` 0.2 | MIT | In use, to read BC7 for graphics cards that can't, and to check it |
| `nv-flip` 0.2.0 (FLIP) | MIT, Apache-2.0 or Zlib | In use, to compare pictures. Optional, because it is only needed for measuring |
| [Khronos PBR Neutral](https://github.com/KhronosGroup/ToneMapping) tone mapper | Apache-2.0 | In use, rewritten in WGSL |
| AgX tone mapper, as in [glsl-tone-map](https://github.com/dmnsgn/glsl-tone-map) | MIT | In use for the film look, rewritten in WGSL |
| `meshopt` 0.7 (meshoptimizer) | MIT or Apache-2.0 | In use, to make simpler meshes. Contains C++ code |
| `png` 0.18 | MIT or Apache-2.0 | In use, for every picture that is saved or shown |
| `rapier3d` 0.36 | Apache-2.0 | In use, for objects that fall and collide |
| `objc2-metal` 0.3 and `objc2` 0.6 | Zlib, Apache-2.0 or MIT | In use on macOS, to read GPU memory and for MetalFX |

No Unreal Engine source code is used.

## Test order

Foundations first, then techniques that others depend on, then the most complex.

1. **Foundations.** Done.
2. **Test scenes and the reference.** Done.
3. **Cascaded shadow maps.** Done.
4. **GPU-driven rendering and LOD.** Done. Impostors and mesh streaming are built, and off in every
   preset, because only large scenes need them, and so are voxel trees and hierarchical instancing. Virtual shadow maps are off in every preset
   because they were slower in the mountains, see [below](#virtual-shadow-maps). Occlusion culling and impostors are on from High on.
5. **Clustered lighting.** Done. Stochastic many-light sampling is built on top of it, for shadows. It
   is off in every preset, because it takes about 5 ms longer on the M1 Max.
6. **GTAO.** Done.
7. **Temporal upscaling** with MetalFX, and with a shader of our own where there is none. Done.
8. **Global illumination.** DDGI is done, with ray queries. Baked probes, a shared distance field,
   SDFGI and hybrid GI were not built.
9. **Screen-space reflections**, falling back to the probes. Built, and only on in Cinematic, because they
   take up to 2.2 ms on the M1 Max.
10. **Shader precompilation, ECS, world streaming.** Streaming of meshes is built, see step 4. The
    others need larger content than the engine can load today.
    [Virtual texturing](virtual-texturing.md) is built, and off by default: it saves
    memory, but a frame takes longer.
11. **Variable rate shading**, if step 7 leaves a reason for it.
12. **Last: virtual shadow maps, Lumen-style GI, virtualized geometry.**
    Virtual shadow maps are built, see step 4. [Virtualized geometry](virtualized-geometry.md) is built too, and off by
    default. Where there are 64-bit atomics, it draws tiny triangles with a compute shader. It was not clearly faster than whole meshes on the M1 Max, and thins out distant trees.
13. **The winners together**, then the presets. Done for what was kept so far. Repeat it after
    every new winner.

## Results so far

Measured on the M1 Max on 29 December 2026, at 2560×1440 output. FLIP is the distance from the
path-traced reference: lower is better.

### Each technique, on versus off

Full runs at 100% scale, before upscaling was added. Every other technique was on. A plus means the
technique costs time, and a minus that it saves time. Memory is how much the total grew when the
technique was added. These runs are from before the fix to the sun's shadow described under
"Presets", which changes FLIP in `outdoor` by about 0.002. The same goes for the table under "Upscaling".

| Technique | Scene | FLIP off → on | GPU ms off → on | Cost | Memory | Verdict |
|---|---|---|---|---|---|---|
| Cascaded shadows | outdoor | 0.527 → 0.369 | 7.12 → 11.31 | +4.19 ms | +67 MiB | Keep |
| | stress | 0.249 → 0.210 | 3.84 → 5.31 | +1.47 ms | | |
| | indoor | 0.877 → 0.839 | 4.54 → 5.50 | +0.96 ms | | |
| | night | 0.220 → 0.220 | 5.44 → 6.55 | +1.11 ms | | No use here: the moon is very weak |
| Culling on the GPU | outdoor | same picture | 14.20 → 11.31 | −2.89 ms | small | Keep |
| | stress | same picture | 7.06 → 5.31 | −1.75 ms | | |
| LOD | stress | 0.208 → 0.210 | 20.96 → 5.31 | −15.65 ms | about 1 MiB | Keep |
| | outdoor | 0.369 → 0.369 | 12.38 → 11.31 | −1.07 ms | | |
| Clustered lighting | night | same picture | 10.14 → 6.55 | −3.59 ms | under 1 MiB | Keep |
| | indoor, one lamp | same picture | 5.44 → 5.50 | +0.06 ms | | |
| GTAO at 100% scale | outdoor | 0.550 → 0.369 | 6.49 → 11.31 | +4.82 ms | +28 MiB | Keep, but only with upscaling |
| | stress | 0.234 → 0.210 | 2.29 → 5.31 | +3.02 ms | | |
| | indoor | 0.846 → 0.839 | 1.74 → 5.50 | +3.76 ms | | Can't replace GI |

The LOD pictures are close to the ones without it, but not the same. After these runs, LOD was made
stricter (half a pixel instead of one) and cracks in it were fixed. A quick run gave 22.53 → 5.42 ms.

Imported plants with leaves cut out by alpha have simpler versions too, since 30 December 2026. Each loose piece, such as a twig,
is simplified on its own. After that, every second small piece is left out and the other
small ones grow, so that they
cover as much as before (Cook et al., 2007). When a mesh could have 5 simpler versions instead of 9, in the forest from `docs/forest.py`, at 1280×720, lit by the
sun and the sky only, without shadows and ambient occlusion:

| | Before | After |
|---|---|---|
| Triangles that the camera sees | 87.8 million | 18.1 million |
| FLIP from full detail | | 0.094 |
| Memory for vertices and triangles | 108 MiB | 187 MiB |

Opening the forest takes about 2 seconds longer on four cores in the cloud. **The speed was not
measured:** this ran on a software graphics card. The path-traced view always uses full detail.

CPU time per frame is 0.3 to 0.8 ms. The stress scene took 2.7 ms until all moving objects were
sent to the graphics card in one write instead of 600.

### Terrain and more simple versions of plants

A terrain is lifted and carved by the water that runs down it: the stream power law, solved as in Braun and
Willett (2013) and used for mountains as in Cordonnier et al. (2016). Its parts have simpler versions that
share their edges, so there are no cracks. A drawing test compares it with the path tracer.

It can be shaped by hand with seven brushes: raise, lower, smooth, flatten, ramp, noise and erode, which lets drops of rain
run down and carry soil as in Beyer (2015). What was shaped is kept apart from the hills, as a height to add at each
point, so it stays when a number of the hills changes, and the hills aren't computed again for a stroke. Only the
parts below the brush are made anew. What generators place on it waits until the mouse is let go. With points 1 m apart and a radius of 20 m, that took about 4 ms a frame on
500 × 500 m and 10 ms on 1 × 1 km on a cloud computer, and about 20 to 30 ms once when the mouse is let go. Only
the points of those parts are sent to the graphics card, which took 0.5 ms instead of 24 to 40 ms for the whole scene
of 537,000 triangles. Their ray structures are also built again in each frame. On the cloud's software graphics card that took
about 0.2 s; it hasn't been timed on a real one.

A mesh had at most 5 simpler versions, each with about half the triangles of the one before. A fir with 446,074
triangles still had 23,374 on the horizon. Since 31 December 2026
there can be 9 for a mesh that still has more than 4,000 triangles, and the fir goes down to 4,694. Smaller
meshes keep 5: with 9, the trees of the stress scene differed more from full detail (an average of 9.2 out of 255
instead of 7.2). An
error that can be seen is still not allowed, so near trees look as before. Not timed on the M1 Max yet.

`docs/valley.py` makes a scene to look at all of this: a square kilometer with a river, a wood and
mountains.

![The valley, path traced, with images of 1024 pixels. The river is dry, because path tracing shows no water.](images/valley.jpg)

### Upscaling

**Quick runs only:** shorter, and with one picture for each scene. Full runs of the drawing sizes are
under "Presets" below.

| Resolution | FLIP stress / outdoor | GPU ms stress / outdoor |
|---|---|---|
| 100%, no upscaling, no antialiasing | 0.212 / 0.358 | 5.41 / 11.05 |
| 67%, MetalFX (default) | 0.216 / 0.353 | 5.32 / 9.22 |
| 50%, MetalFX | 0.217 / 0.351 | 4.30 / 7.53 |
| 67%, simple stretching | 0.214 / not measured | 3.17 / not measured |
| 100%, MetalFX only as antialiasing | 0.215 / not measured | 8.18 / not measured |

Since 31 December 2026 the drawing size only counts with upscaling. Without it, everything is drawn at
100%, so "simple stretching" is not possible any more.

Verdict: keep, at 67%. FLIP hardly changes because wrong lighting outweighs everything else. Close
up, edges are smooth instead of jagged. The memory of each drawing size
is under "Presets".

Where there is no MetalFX, a shader of our own does the same, in the spirit of Unreal Engine's temporal
upscaling (Karis, "High Quality Temporal Supersampling", 2014).
Each frame is drawn a fraction of a pixel to the side and added to the earlier ones, which move along with
what they show. They start anew when the camera jumps: by more than 10 m and four times as far as in the frame before, or by more than 45°. It takes 0.14 ms on an RTX 5070 Ti at 2560×1440. A test compares it with a picture of 16 times as many pixels. These are its
differences at 480×270 on that card, from 0 to 255, without upscaling and with it:

| Drawn at | `outdoor`, still | `outdoor`, moving | `night`, still | `night`, moving |
|---|---|---|---|---|
| 50% | 15.3, **7.1** | 15.3, **11.8** | 6.7, **2.6** | 6.7, **6.1** |
| 67% | 14.4, **9.4** | 14.4, **11.6** | 5.5, **2.8** | 5.5, **5.1** |
| 100% | 14.0, **5.2** | 14.0, **9.6** | 3.5, **1.7** | **3.5**, 4.7 |

So it is closer to the truth, except at 100% in a moving scene with few edges: there the picture is a
little softer than without it. It was not compared with MetalFX.

Ghosting, flicker and light leaking have not been measured yet.

### NVIDIA DLSS

`cargo run --release --features dlss` after `./get-dlss.sh`, on a GeForce RTX graphics card with Vulkan. The Render tab then has a menu
with the modes of DLSS. While one is on, it sets the resolution. `--with high+dlss+scale67` does the same. Auto, or `dlssauto`, takes
the mode that NVIDIA advises for the size of the picture: Quality up to 2560×1440, Performance up to 4K, and Ultra Performance above.
Another menu has frame generation: `--with high+dlss+scale67+frames4`.

- **Super Resolution** upscales in place of MetalFX or our own shader. **DLAA** is the same at 100%, so only antialiasing.
- **Frame Generation** shows one to five made-up frames for each that is drawn, as many as the graphics card can. They look
  smoother, but a game answers no faster: the frame that was drawn is held back until the made-up ones were shown.
  With VSync, each made-up frame takes a turn of the screen. So that at least 30 a second are drawn, a 60 Hz screen gets 2x at
  most, and one with 120 Hz 4x. That needs a system that tells how fast the screen is. While nothing moves, none are made. NVIDIA's guide gives
  a few hundred megabytes of graphics memory for it.

Measured on an RTX 5070 Ti with Linux, Vulkan and driver 595.99.02, with the High preset and without a window, on 2027-01-02. Frames a second, with the
milliseconds of the graphics card in brackets. The runs at 4K were quick ones.

| Mode | Forest, 1440p | Forest, 4K | `outdoor`, 1440p | `outdoor`, 4K |
|---|---|---|---|---|
| 100%, no upscaling | 73 (13.38) | 53 (19.04) | 343 (2.90) | 232 (4.27) |
| 67%, our own shader | 88 (11.39) | 67 (14.88) | 417 (2.39) | 298 (3.33) |
| DLAA, 100% | 70 (14.32) | 48 (20.67) | 260 (3.83) | 163 (6.09) |
| Quality, 67% | 83 (12.09) | 62 (16.10) | 323 (3.08) | 218 (4.55) |
| Balanced, 58% | 86 (11.65) | 65 (15.22) | 340 (2.93) | 234 (4.24) |
| Performance, 50% | 87 (11.47) | 66 (15.07) | 338 (2.94) | 219 (4.51) |
| Ultra Performance, 33% | 92 (10.89) | 73 (13.69) | 389 (2.56) | 266 (3.71) |

The same test as for our own shader, drawn at 67%. Lower is closer to the truth:

| | `outdoor`, still | `outdoor`, moving | `night`, still | `night`, moving |
|---|---|---|---|---|
| Our own shader | 9.4 | 11.6 | 2.8 | 5.1 |
| DLSS | **5.1** | **9.8** | **1.7** | **3.5** |

Verdict: DLSS looks better than our own shader and costs more time. In scenes as light as `outdoor`, its Quality mode is slower than no upscaling at all.
Performance was slower than Balanced there at 4K, probably because NVIDIA uses a larger network for it: its guide gives 2.98 ms instead of 2.11 on an
RTX 5070. DLSS itself was not timed, but DLAA took about 0.9 ms longer than no upscaling at 1440p and 1.6 to 1.8 at 4K. Windows and the real window
were not tested.

Since these measurements, the images of materials are read as finely as for the full size, and a little finer, as NVIDIA asks. Otherwise they are
blurry. That was not measured with DLSS. With our own shader at 50%, it brought a floor and a cube with detailed images from 25.3 to 13.9 away from
the truth, where nothing moved. Our own shader and MetalFX don't do it yet, because it was not checked for flicker.

Frame Generation on the same kind of card and driver, on top of Quality (67%) and the High preset, on 2027-01-02. Frames a second, drawn and shown.
The runs at 4K were quick ones:

| Frame Generation | Forest, 1440p | Forest with Voxel Trees, 1440p | `outdoor`, 1440p | Forest, 4K | Forest with Voxel Trees, 4K | `outdoor`, 4K |
|---|---|---|---|---|---|---|
| Off | 83 | 123 | 328 | 62 | 84 | 222 |
| 2x | 72, **145** | 101, **203** | 209, **419** | 55, **109** | 71, **143** | 150, **300** |
| 3x | 68, **205** | | 179, **537** | 51, **154** | | 127, **381** |
| 4x | 65, **260** | 87, **349** | 156, **625** | 48, **193** | 61, **243** | 110, **440** |
| 5x | 62, **308** | | 139, **694** | 46, **228** | | 97, **485** |
| 6x | 59, **353** | 77, **459** | 125, **749** | 43, **259** | 53, **318** | 87, **521** |

A test compares made-up frames with what really is there at that moment, with 50 ms between two drawn ones at 1280×720. From 0 to 255, they were 5.0 to 5.6
away from the truth in `outdoor`, where the closer drawn frame was 14.0 to 21.3 away, and 0.5 to 0.6 in `indoor`, where it was 0.6 to 1.5 away.

Verdict: worth it where a game already draws about 60 frames a second, and the screen can show more. Making frames up takes time as well, so fewer are drawn.
These numbers are what the card can make without a window. How evenly a real screen shows them, how much later a key is seen, and Windows were not tested.

Not built:

- **Ray Reconstruction**, which cleans up rays. It wants the noisy light of each ray, which no pass here gives out as it asks.
- Even spacing when the processor is what limits the frames. The thread that runs the game also shows the frames, so it can only spread the
  made-up ones over time in which it has nothing else to do. Without any, they come in a burst, and the higher number looks no smoother.
- **Reflex**, which shortens the wait between a key and the picture. NVIDIA requires it in what is released with Frame Generation.

Before anyone gets a build with DLSS in it, NVIDIA's license and guides ask for this:

- Written approval by NVIDIA of its marks, and of naming it on a website.
- The logo on the start screen or in the credits, and the notice that is in the About window already.
- NVIDIA's list for a release names an application id from them. Until then, `src/dlss/ngx.rs` has an id of our own, which they allow.
- Reflex, as above, and a notice to NVIDIA before something is sold.
- A license for those who get it that protects NVIDIA's files, which MIT alone does not do.

### Presets

Everything that was kept, together. Full runs on 30 December 2026, except "before", which is from 29
December. They were made before simpler versions of imported plants and materials made of nodes were
added, which the test scenes don't use. "Before" has no shadows, culling, LOD, clusters, ambient
occlusion or upscaling. GPU 99% is the time that the slowest 1% of frames reach or exceed.

| Preset | Resolution | GTAO | Bounced light | Lamp shadows |
|---|---|---|---|---|
| Before | 100%, no antialiasing | no | no | no |
| Low | 50% | no | no | no |
| Medium | 50% | yes | no | no |
| High (default) | 67% | yes | yes | yes |
| Ultra | 80% | yes | yes | yes |
| Cinematic | 80% | yes | yes | yes |

High, Ultra and Cinematic have demand-driven probes since 1 January 2027, which the measurements below don't include. Nor do they include the two widest grids of probes, which came on a day later.

Cinematic also has fog that light shines through, clouds, contact shadows, screen-space
reflections, subsurface scattering, wind and occlusion culling. It was added on 31 December 2026 and is
not in the measurements below.

The sun, lamps, the sky, culling, shadows, LOD, clustered lights, upscaling and the film look are on in every preset. Change it with `--with ultra` or in the Render menu. These were made
with MetalFX. With all of these sets run one after
the other, the graphics memory was 434 to 459 MiB.

| Scene | Preset | FLIP | GPU ms | GPU 99% | CPU ms |
|---|---|---|---|---|---|
| indoor | before | 0.878 | 0.72 | 1.20 | 0.14 |
| indoor | low | 0.847 | 2.88 | 3.03 | 0.39 |
| indoor | medium | 0.838 | 3.65 | 3.82 | 0.41 |
| indoor | high | 0.184 | 7.45 | 8.55 | 0.95 |
| indoor | ultra | 0.179 | 9.23 | 10.29 | 0.96 |
| outdoor | before | 0.646 | 3.16 | 3.57 | 0.19 |
| outdoor | low | 0.550 | 7.48 | 8.76 | 0.55 |
| outdoor | medium | 0.363 | 8.39 | 9.44 | 0.60 |
| outdoor | high | 0.201 | 13.26 | 14.69 | 0.80 |
| outdoor | ultra | 0.197 | 15.39 | 16.99 | 0.82 |
| night | before | 0.219 | 5.40 | 5.82 | 0.20 |
| night | low | 0.220 | 3.28 | 3.46 | 0.41 |
| night | medium | 0.220 | 4.01 | 4.25 | 0.45 |
| night | high | 0.101 | 8.88 | 10.09 | 1.28 |
| night | ultra | 0.102 | 10.92 | 11.86 | 1.29 |
| stress | before | 0.266 | 9.11 | 9.51 | 0.44 |
| stress | low | 0.236 | 3.65 | 3.91 | 0.68 |
| stress | medium | 0.212 | 4.36 | 5.70 | 0.70 |
| stress | high | 0.088 | 7.03 | 8.13 | 1.46 |
| stress | ultra | 0.087 | 8.07 | 9.34 | 1.49 |

Every preset in this table takes less than 16.6 ms on average in every scene. Cinematic doesn't, see "What every setting costs". In `outdoor`, the slowest 1% of
frames of Ultra are just over it.

### On an RTX 5070 Ti

Drawn with Vulkan on Linux on 1 January 2027, at 2560×1440, in milliseconds of graphics card time. The presets are full runs, and the forest and the second table
**quick runs only**, all made before the fast path for tiny triangles and before demand-driven probes came on. The M1 Max column has the full runs above, and 47 ms for the forest is from [virtual-texturing.md](virtual-texturing.md).

| Scene | Low | Medium | High | High on the M1 Max | Ultra | Cinematic |
|---|---|---|---|---|---|---|
| indoor | 0.36 | 0.44 | 0.95 | 7.45 | 1.17 | 2.42 |
| outdoor | 1.81 | 1.87 | 2.26 | 13.26 | 2.62 | 7.70 |
| night | 0.50 | 0.58 | 1.19 | 8.88 | 1.43 | 3.01 |
| stress | 0.75 | 0.81 | 1.13 | 7.03 | 1.27 | 2.72 |
| forest of `docs/forest.py` | not measured | not measured | 11.49 | about 47 | not measured | 14.04 |

Every technique works there. This is what the ones for large scenes do to High:

| High, and | stress | forest, 237 million triangles |
|---|---|---|
| nothing else | 1.17 | 11.49 |
| without simpler versions (`lod`) | 8.07 | 50.89 |
| without culling | 2.03 | 15.52 |
| virtualized geometry | 1.46 | 10.91 |
| virtual shadow maps | 1.74 | **6.01** |
| occlusion culling | 1.11 | 11.56 |
| impostors | 1.11 | 11.24 |
| streaming | 1.17 | 11.48 |
| virtual texturing | 1.20 | 11.70 |

So virtual shadow maps, which cost time in small scenes, nearly halve it in a dense forest: the usual ones take 5.8 ms
there, drawn again in every frame, and these are kept while neither the sun nor the trees move. Cinematic gains
nothing from that, because it drew the usual ones as well. Virtualized geometry
gains 5% in the forest. Occlusion culling, impostors and streaming change it by about 2% at most, and virtual texturing costs 2%.

### What every setting costs

Measured on 1 January 2027 on the M1 Max at 2560×1440, in quick runs, so differences of about 0.1 ms mean little. Each number
is how many more milliseconds the graphics card needs for a frame with the setting than without it,
in High without demand-driven probes and the two widest grids of probes. Below zero, it is faster with it. The last scene is
[every-setting.json](every-setting.json), which has something to do for every setting but hierarchical instancing.

| Setting | outdoor | night | stress | indoor | every-setting |
|---|---|---|---|---|---|
| Sun, measured a day later | 1.7 | 0.9 | 0.8 | 0.7 | 1.1 |
| Sun shadows | 1.8 | 1.2 | 0.8 | 0.9 | 1.1 |
| GTAO | 0.9 | 0.9 | 0.7 | 1.0 | 1.1 |
| Bounced light | 3.5 | 1.7 | 2.8 | 1.7 | 1.9 |
| Lamp shadows | no lamps | 2.2 | no lamps | 1.1 | 1.9 |
| Clusters | 0.0 | -3.4 | 0.0 | 0.1 | 0.1 |
| Culling | -3.2 | 0.0 | -2.0 | 0.0 | -0.1 |
| LOD | -0.4 | 0.0 | -11.7 | 0.0 | 0.0 |
| Upscaling from 67%, against 100% | -2.1 | -3.4 | -0.7 | -2.2 | -1.2 |
| Film look | Plain | Plain | Plain | Plain | 0.8 |
| Demand-driven probes | -1.5 | 0.0 | -0.6 | 0.2 | 0.0 |
| Occlusion culling | 0.4 | 0.2 | -0.1 | 0.2 | 0.2 |
| Impostors | 0.1 | 0.0 | 0.3 | 0.1 | 0.1 |
| Virtualized geometry | 1.3 | 0.1 | 0.7 | 0.1 | 0.1 |
| Streaming | 0.1 | 0.0 | 0.0 | 0.0 | 0.0 |
| Virtual texturing | no images | no images | no images | no images | 0.0 |
| Many Lights, instead of lamp shadows | no lamps | 5.0 | no lamps | 5.4, an earlier version | 3.2, an earlier version |
| Virtual shadow maps | 6.1 | 1.2 | 0.0 | 1.2 | 1.0 |
| Fog and clouds | 0.5 | 2.3 | 0.4 | no fog | 2.0 |
| Wind | no wind | no wind | no wind | no wind | 0.0 |
| Contact shadows | 0.6 | 1.6 | 0.2 | 0.6 | 0.8 |
| Reflections | 2.2 | 0.5 | 1.2 | 1.0 | 0.5 |
| Subsurface scattering | none | none | none | none | 0.3 |
| Depth of field | 2.4 | 3.3 | 1.8 | 3.6 | 2.9 |
| Motion blur | 2.1 | 1.9 | 2.1 | 0.9 | 2.0 |
| Automatic exposure | 0.2 | 0.1 | 0.1 | 0.2 | 0.1 |

Occlusion culling, impostors, streaming and virtual texturing are meant for large landscapes, and these scenes are too
small to show what they save. In a landscape of mountains with very many plants, on the same Mac at 2056×1290 in High, a frame took this many ms:

| Setting | Camera stands still, off → on | Camera moves, off → on |
|---|---|---|
| LOD | 339 → 62 | 723 → 83 |
| Occlusion culling | 94 → 62 | 102 → 83 |
| Impostors | 71 → 62 | 208 → 83 |
| Streaming, which saved 1.1 GB | 59 → 50 | 78 → 139 |
| Virtual texturing | 59 → 68 | 78 → 92 |
| Virtualized geometry, with 1.7 GB more | 59 → 51 | 78 → 78 |
| Wind | 68 → 68 | 81 → 84 |

These are single runs in the window, which differed by up to 7%.

Settings with nothing to do are left out since then, and contact shadows take fewer steps. That made Cinematic faster:

| Scene | Cinematic before | Cinematic after |
|---|---|---|
| outdoor | 27.6 | 26.7 |
| night | 20.9 | 20.0 |
| stress | 13.1 | 12.6 |
| indoor | 16.7 | 14.5 |
| every-setting | 18.3 | 17.9 |

Demand-driven probes came on after that, so High, Ultra and Cinematic should be faster still where the first table says so.

### Bounced light and lamp shadows

DDGI (Majercik et al., 2019): five grids of 16 × 8 × 16 probes around the camera, 0.6, 1.8, 5.4, 16.2 and 48.6 m
apart, so light bounces up to about 390 m away. Each frame lights 512 of the 10,240 probes with 64 rays each. The two lamps that light most of
what is around the camera cast shadows, from six maps of 1024×1024 each.

Each was switched off in High, to see what it adds:

| Technique | Scene | FLIP off → on | GPU ms off → on | Cost | Verdict |
|---|---|---|---|---|---|
| Bounced light | indoor | 0.838 → 0.185 | 6.01 → 7.45 | +1.44 ms | Keep |
| | outdoor | 0.365 → 0.201 | 10.27 → 13.26 | +2.99 ms | |
| | night | 0.214 → 0.101 | 7.58 → 8.88 | +1.30 ms | |
| | stress | 0.212 → 0.088 | 5.46 → 7.03 | +1.57 ms | |
| Lamp shadows | night | 0.117 → 0.101 | 6.81 → 8.88 | +2.07 ms | Keep |
| | indoor, one lamp | 0.182 → 0.185 | 6.39 → 7.45 | +1.06 ms | Little use with one lamp |

Bounced light stays within the 4 ms planned for GI and reflections. Without it, lamp shadows change
little indoors, because the sky lights everything far too much.

Each picture shows, from left to right: before, High without bounced light and lamp shadows, and the
reference. They were not taken again since those were added, nor since GTAO got lighter and demand-driven
probes and its two widest grids came on.

![indoor](images/indoor.jpg)
![outdoor](images/outdoor.jpg)
![night](images/night.jpg)
![stress](images/stress.jpg)

The table is from before the two widest grids, which came on 2 January 2027. Without them, everything more than about 43 m away only had the even light
of the sky. In a test town 80 to 250 m away, FLIP against the path tracer went from 0.060 to 0.055 at 480×270 with a software graphics card,
and shaded walls have the color of the lit ones beside them. With `demandprobes`, each frame has as many rays as before. Without it,
each probe has its turn every 20 frames instead of 12. Before the first picture of a scene, two thirds more rays are followed. The time on the M1 Max isn't measured yet.

### Simple Leaves

Rays of bounced light have to ask the image of a leaf for its holes wherever they meet one, and a detailed fir has hundreds of thousands
of triangles. With `simpleleaves`, they meet up to 16,384 patches for each mesh of leaves instead, made from the voxels of Voxel Trees.
That is for leaves with holes, or with more triangles than that. Others, and those that Voxel Trees leaves out, stay as they are.
A patch is a triangle without holes, with the average color of the leaves around it. All together cover as much as the leaves.

262,144 rays through the firs, saplings and ferns of `docs/forest.py`, on a software graphics card:

| | Real leaves | Patches |
|---|---|---|
| Rays that get further than 2 m, 8 m and 32 m | 90.6%, 67.4%, 34.4% | 90.0%, 66.2%, 33.1% |
| Brightness of what they hit | 0.094 | 0.094 |
| Questions about holes for each ray | 0.39 | 0 |
| Time for all rays | 1,118 ms | 849 ms |
| Time to prepare the scene | 6.9 s | 2.0 s |

Times of a software card only hint at those of a real one. It isn't measured on the M1 Max yet, so it is off in every preset. Switch it on in the
Render tab, or with `--with high+simpleleaves`. It does nothing with `manylights`, whose shadows show single leaves, and path tracing always has
the real leaves.

### Demand-driven light probes

`demandprobes` lights 128 probes a frame instead of 512, a quarter of the rays: those that the picture
depends on most, instead of every probe in turn. After an edit it is 512 until the light has settled. How it
works, and every measurement of the prototype, is in
[Demand-driven light probes](research/demand-driven-light-probes.pdf). It was measured on a
MacBook Pro with an M1 Max, the errors at 640×360 and the times at 2560×1440. Each error is from one run, so
a few percent can be chance:

| Scene | Error of the bounced light | GPU ms off → on |
|---|---|---|
| indoor | 46% lower | 13.0 → 13.3 |
| night | 8% lower | 15.4 → 15.3 |
| stress | 2% lower | 11.7 → 11.3 |
| outdoor | the same | 19.6 → 18.3 |

These are errors of the bounced light alone. Of the whole picture, FLIP in `indoor` went from 0.316 to
0.310 with the finished version, at 2560×1440 with a software graphics card, so without upscaling.

The finished version is faster than that: `outdoor` went from 12.2 to 10.7 ms and `stress` from 7.7 to
7.1, and the other scenes stayed the same. FLIP of the whole picture at 480×270 is as good or better in `indoor`, `night` and
`outdoor`. So it is on in High, Ultra and Cinematic. Switch it off in the **Render** tab, or with
`--with high-demandprobes`.

### Screen-space reflections

Smooth surfaces mirror what else is in the picture. A ray is followed across the depth of the picture,
and crosses up to 64 pixels at once where nothing is in the way (Uludag, 2014, and
[AMD's SSSR](https://gpuopen.com/fidelityfx-sssr/)). What it hits is looked up in the previous frame, which
is already lit. Rough surfaces mirror a blurred version of it, and very rough ones only the probes and
the sky, as before. Nothing is random, so it needs no denoiser, and works without upscaling too.

What the camera doesn't see can't be mirrored this way (see *Reflections of what is not in the picture* below): the underside of an object, or what is beyond the edge of
the picture. There the probes and the sky are shown, and the edge of the mirrored part can look torn.
What has **Emissive** is left out, as in the path tracer, because the lamp inside it already has a highlight. The
first picture is drawn twice, so that saved pictures have reflections too.

A floor like a mirror with a few objects on it, at 320×180 while the camera moves, compared with 64
samples of the path tracer, from 0 to 255, on a software graphics card:

| | Without | With |
|---|---|---|
| Sun, lamps and sky only | 16.5 | 12.9 |

It takes 0.5 to 2.2 ms on the M1 Max, see "What every setting costs", so it is off in every preset but Cinematic. Switch it on in the Render
tab, or with `--with high+reflections`.

### Reflections of what is not in the picture

With `rayreflections` (**Ray Reflections** in the Render tab) in addition to `reflections`, each pixel of a smooth surface whose
reflection is not in the picture follows a ray instead: to what is behind the camera, below a table or around a corner. What it hits is
lit by the sun, all lamps, the probes and the sky. One shadow ray goes to the sun and one to a lamp picked at random, so the shadows of several lamps are noisy until upscaling has gathered some frames. So a mirror in a mirror shows only the sky and what the probes know.

Each pixel follows one ray in the middle of what it mirrors. For rougher surfaces, a second pass blurs what the rays and the picture found
together, as wide as the roughness and the distance of what is mirrored ask for. From a roughness of 0.45 on it fades out, and at 0.65 no ray is followed.

Two plates in front of the camera and colored things behind it, compared with 128 samples of the path tracer in blocks of
8 × 8 pixels, from 0 to 255, on a software graphics card. Much of what is left is light that the plates throw on the floor, which realtime doesn't have:

| | Reflections | With Ray Reflections |
|---|---|---|
| Sun, lamp, sky and bounced light | 11.3 | 7.8 |

It needs a graphics card that can trace rays. Water and glass don't use it yet. **Not timed on a real graphics card**, so no preset has it.

### Impostors

A detailed model that covers a few pixels still costs its simplest mesh. With `impostors`, it is drawn as
two triangles that show pictures of it (octahedral impostors, Brucks, 2018). Each mesh gets 121 pictures
from all around, 48 pixels wide. They hold its color, direction, roughness and depth, so light, shadows,
fog and movement work as on the mesh. The three pictures closest to the camera's direction are mixed.
An object changes to them once it is less than 48 pixels wide, so that no pixel gets larger than one of the
screen. Its shadow still comes from the mesh.

The pictures are taken in the background, one row in each frame, and only when a mesh or its images
change. Each model takes about 4.5 MB, up to 48 models. Meshes that are down
to fewer than 100 triangles at that size, glowing objects, materials made of nodes, and images that repeat
every meter keep their meshes.

At 480×270, with a camera 6 m higher than usual, on a software graphics card. The difference is from 0 to
255, and comes mostly from outlines and leaves of a pixel:

| Scene | Objects drawn as impostors | Difference from the meshes |
|---|---|---|
| `outdoor` | 596 | 5.8 |
| `stress` | 6,399 | 8.0 |

On the M1 Max it saves nothing in the test scenes, see "What every setting costs", so it is off in every preset. Switch it on in the Render
tab, or with `--with high+impostors`.

### Voxel trees

A detailed fir has millions of triangles, and far away each is much smaller than a pixel. Simpler meshes don't help
leaves much: with fewer triangles, the crown gets thin. With `voxeltrees`, distant leaves are drawn as voxels the
size of a pixel, an idea from [Nanite Foliage](https://dev.epicgames.com/documentation/en-us/unreal-engine/nanite-foliage).

- Each mesh of leaves becomes a list of up to 262,144 places on its surface, all for equally much of it, without those
  in holes. Each has a color, a direction and how rough it is, in 16 bytes, so no image is read while drawing.
- Any first part of the list is spread evenly over the plant. Each view takes 1.5 for every pixel of surface, as some
  hide others. Those seen from the side are left out by chance, so that a leaf covers as much as its triangles would.
- One voxel is drawn as one point. Every graphics card can do that, also the M1, which
  has no 64-bit atomics.
- A plant changes to voxels once its triangles are at most two pixels long, as the shape of longer ones can be seen. The camera and each part of the sun's shadow
  decide that for themselves.

Trunks, images that repeat every meter, materials made of nodes, glowing, see-through and animated things, lamp shadows and virtual shadow maps keep
their meshes. So do rays, unless `simpleleaves` is on. The lists are made in the background once it is switched on, and again
for meshes that are edited.

Time on the graphics card for a frame of the fir forest from `docs/forest.py` at 2560×1440:

| | `high` | with `voxeltrees` |
|---|---|---|
| M1 Max | 40.2 ms | 26.3 ms |
| RTX 5070 Ti, drawn at full size | 11.5 ms | 7.5 ms |

Most of the gain is in the G-buffer: 18.9 to 7.8 ms on the M1 Max. Shadows gain a little there (20.3 to 18.3 ms). Simple leaves, as in `outdoor` and `stress`, take as long as before. Voxels flicker no more than
meshes in neighbouring frames. Low plants in the middle distance look a little grainy from close up.

It is off in every preset. Switch it on in the Render tab, or with `--with high+voxeltrees`.

### Hierarchical instancing

A detailed tree is usually made of a few twigs that were placed hundreds of times, turned and resized, and then written to its
file as one large mesh. With `hierarchicalinstancing`, those twigs are found again and stay in graphics memory once, an idea
from [Nanite Foliage](https://dev.epicgames.com/documentation/en-us/unreal-engine/nanite-foliage).

- The search goes through the triangles in the order of the file. A copy uses the same places on the images in the same order,
  and its corners are a turned, moved and resized version of the first one, to a thousandth of its size. It takes about 0.1
  to 0.5 seconds for each detailed tree, when the technique is switched on or a scene is opened with it.
- Each twig gets simpler versions of its own, made like those of a whole plant. Close trees are drawn as copies of them, by
  the graphics card without more work for the processor. This counts for the picture, the usual sun shadows and lamp shadows.
- From a version with at most a sixteenth of the triangles on, a tree is one mesh as before, because
  thousands of tiny copies would only be slower. Light rays and virtual shadow maps use that version close up too. What is see-through
  always stays one mesh.

What it does to the needles of the trees from Poly Haven that `docs/forest.py` uses:

| | Triangles | Twigs | Copies | Memory without | with |
|---|---|---|---|---|---|
| fir_tree_01 | 446,074 | 5 | 418 | 48 MB | 2.9 MB |
| fir_sapling_medium, three trees | 1,512,103 | 7 each | 592 | 116 MB | 10.9 MB |
| fir_sapling | 431,581 | none found | | | |

With bounced light, what is prepared for its rays gets smaller too: a scene with only the first tree takes 263 instead of 359 MB
in all. From inside its crown, 0.03% of the pixels differ visibly. Both were measured on a software graphics card. How long a
frame takes with it was not measured yet.

It does nothing for meshes with fewer than 20,000 triangles, without images, with bones, or that repeat less than four times. The needles
of `fir_sapling` are bent along their branches, so no two are the same. It doesn't work together with `streaming`, and virtualized
geometry keeps its own copy of all meshes. Path tracing always has whole trees. It is off in every preset. Switch it on in the Render tab, or with
`--with high+hierarchicalinstancing`.

### Virtual shadow maps

The usual shadow maps of the sun end 120 m from the camera. With `virtualshadows`, there are shadows as far
as the picture shows anything, with texels about as small as its pixels. The shadow has ten levels of detail, cut into pages of 128×128 texels.
Each frame notes which pages its pixels need, and only those are drawn, one or two frames later, or a few more if there are many. Until
then a coarser page is shown. Pages stay until something in them moves, an edit changes what casts shadows or the sun
turns, so where nothing moves, they cost no drawing.

A tree 210 m away and its shadow, through a long lens, compared with the path tracer: the usual shadow maps show no
shadow there, and virtual ones show the same shape as the path tracer. Pages that were kept while an object turned, the camera
moved and an object was edited look the same as new ones (0.03 of 255 difference).

It takes about 140 MB of graphics memory, and a graphics card that can cut triangles off at the edge of a page (clip distances).
Without that, the usual shadow maps stay on. A sun that turns all the time redraws all pages in each frame, which is
likely slower than the usual shadow maps. Previews of cameras use the usual ones. Switch them on in the Render tab, or
with `--with high+virtualshadows`.

**They are off in every preset, because they were slower in a large landscape.** On the M1 Max, at 2056×1290, at a lake with
dense grass in the mountains (1.8 million objects), a frame of High took 59 ms with the usual shadow maps and 58 ms with
virtual ones while the camera stood still, and 78 and 124 ms while it moved. Virtual ones also took about 7 ms more of the
processor's time. In Cinematic, which has wind, a frame there took 431 ms, 323 of them for drawing pages: every page that a
swaying plant within 20 m touches is drawn again in each frame. That wind is the reason is likely, but not measured on
its own.

### Occlusion culling

With `occlusion`, objects that are hidden behind others aren't drawn. Each frame first draws what the last
one showed, makes smaller and smaller pictures of its depth, and compares every other object with those.
What isn't hidden is drawn too, so nothing is missing, not even after the camera jumps. In all of these scenes, the
pictures are exactly the same with and without it.

How much the camera draws, at 480×270 with LOD:

| Scene | Objects without | with | Triangles without | with |
|---|---|---|---|---|
| A city of 1,600 houses, seen from a street | 5,250 | 220 | 967,506 | 31,442 |
| `stress`, with high walls | 6,512 | 1,834 | 1,305,174 | 368,774 |
| `outdoor`, a meadow | 10,757 | 10,704 | 775,489 | 773,764 |
| `indoor`, one room | 23 | 23 | 1,380 | 1,380 |

So it pays off between houses or walls, and only costs time in the open, where nothing hides much. In the
stress scene, drawing everything takes 0.34 ms on the M1 Max, and it can't save more than that there. It is meant for
worlds with far more to draw. It only helps the camera's picture, not shadows, and virtualized geometry and voxel trees don't use
it. On the M1 Max it saves 0.1 ms in `stress` and costs up to 0.4 ms elsewhere, see "What every setting costs", so it is off in every preset but Cinematic. Switch it on in the Render tab,
or with `--with high+occlusion`.

### Cloth and hair

Parts of a character can swing: a cloak, a skirt or hair. `src/cloth.rs` moves up to 1,400 points for each piece of cloth and
1,600 for each part of hair on the processor, 480 times a second whatever the frame rate is. The graphics card then bends the mesh with
them as it does with bones (`src/skinning.rs`), so shadows, motion blur and path tracing follow. The wind of the
World tab moves them too, also without the technique `wind`, which is for plants.

| Part | From |
| --- | --- |
| Many small steps with one round of corrections each | "Small Steps in Physics Simulation" (Macklin et al., 2019), with the springs of "XPBD" (Macklin et al., 2016) |
| No point gets further from where the cloth is held than the cloth is long | "Long Range Attachments" (Kim et al., 2012), which Unreal's cloth has too |
| Hair goes back to its style | "Real-time Hair Simulation with Efficient Hair Style Preservation" (Han and Harada, 2012) |
| The body is a rounded stick for each bone | Found from the mesh, so nobody has to place them |

Hair is strips with images instead of single strands, because those cost many times as much to draw. Vertex Block Descent (Chen et
al., 2024) is better for stiff things that lie in piles, which a cloak isn't. Left out: cloth that touches itself or other
objects, painted weights, and cloth without a skeleton, such as flags. Further away than 50 m it follows the bones only.
A cloak of 1,200 points takes 2 ms for each picture at 60 frames per second on one core of a server, and the parts of a character share
several cores. **The speed on the M1 Max is not measured yet.**

### Fog and clouds

The usual fog hides distant things in the color of the sky. With `volumetrics`, light shines through it: the air
around the camera is cut into 160×90×80 cells up to 400 m away, and each collects light from the sun, the sky
and the lamps, with their shadow maps. So there are beams of light behind trees and glows around lamps.
Each cell looks at the sun and the sky from four places and at the lamps from two, which halves the time of many
lamps and can't be seen in pictures of a night street and a market with 645 lamps.
Fog can also lie low, with `Fog height` in the World tab.

Clouds are drawn at half the width and height of the picture, with 40 steps through a layer 700 m thick. They
shade the ground, and drift with the wind. `Clouds` in the World tab says how much of the sky they cover, and
it is 0 in every scene until someone changes that.

Not in it: probes, mirrors and path tracing don't see the clouds, only two lamps cast shadows in fog, and a camera
above the clouds sees them behind everything else. With virtual shadow maps on, the usual ones are drawn too, for
the fog (and for water, smoke and dust, also without fog). It takes about 45 MB of graphics memory at 1920×1080, estimated from the sizes of its textures. It takes 0.4 to 2.3 ms on the M1 Max, see "What every setting costs" (measured before lamps were looked at from fewer places), so it is off in every
preset but Cinematic. Switch it on in the Render tab, or with `--with high+volumetrics`.

### Wind

With `wind`, everything whose `Sway` is above 0 bends in the wind while the scene plays, and its leaves tremble.
Trees and grass from the Add menu have a sway of 1, also in older scenes. For imported plants it is set in the inspector, on each of
their parts. The graphics card moves the vertices, so it needs no extra memory, and shadow maps, virtual shadow
maps and virtualized geometry follow. Motion vectors do too, so that temporal upscaling doesn't smear.

Not in it: rays, so bounced light, `manylights` and path tracing show plants standing still. Impostors lean as a whole, and their leaves don't tremble by themselves. With
virtual shadow maps, pages with plants in them are drawn again in each frame. It costs nothing that can be
measured in a small scene on the M1 Max, and about 3 ms in a large landscape. It is off in every preset but Cinematic. Switch it on in the Render tab, or with `--with high+wind`.

### Nodes of materials

The nodes are named as in Unreal Engine (`src/material_graph.rs`). Each becomes shader code, and the same formula on the
processor for displacement (`src/material_values.rs`). A test compares both (`the_graphics_card_gives_the_same`).

- **Scene Depth**, **Scene Color** and **Depth Fade** know what is behind a see-through surface only in realtime. Path
  tracing takes it for very far away and black, so nothing fades there. **DDX** and **DDY** give 0 when path traced.
- **Normal From Height** and **Bump Offset** look deep, but move nothing. Displacement does.
- **Per Instance Random** is the same for all parts of an object, and changes if objects before it are deleted. It is
  always 0.5 in previews and decals, and in displacement, where objects that look the same share their shape.
- **DDX**, **DDY**, **Antialiased Mask** and **Normal From Height** work out everything before them several times. No more
  than four can follow each other.
- With virtual shadow maps, the shadow of a mask that depends on the camera, such as one with **Pixel Depth**, is only drawn
  again when something else changes.
- Displacement has no camera. It takes each point as seen from straight above.
- A **Material Function** is a material with **Function Output** nodes that other materials use as one node
  (`src/material_functions.rs`). Before a graph becomes shader code, the nodes of its functions are put in their place, so a
  function costs the same as its nodes. It has at most eight inputs and four results, can use other functions, but not
  itself, and changes what uses it once it is applied. Named reroutes are taken away in the same step.
- **Shader Code and Cost** counts math and image reads in the code of a material. It is no measured time.

Not built: **Vertex Color**, because meshes keep none, **Custom** code, because a mistake in it would stop every shader,
and the size of an object's box. **World Position Offset** is missing too: wind and displacement move surfaces.

### Shading models

**Shading Model** of a material says how light and its surface act on each other, as in Unreal Engine: Default Lit, Unlit,
Subsurface, Two Sided Foliage, Clear Coat, Cloth or Hair. Each makes other inputs of the Material node count, and the rest
are dimmed. Realtime and path tracing use the same formulas in `src/shaders/common.wgsl`, and a test compares a ball of
each in both (`every_shading_looks_alike_in_realtime_and_path_traced`).

- **Clear Coat** is a clear layer with its own roughness on top. It mirrors 4% of the light from straight ahead and more at the
  edges, and what is below gets the rest.
- **Cloth** adds soft fibers with the distribution of "Production Friendly Microfacet Sheen BRDF" (Estevez and Kulla, 2017).
- **Hair** is for strips with an image of strands that run from its top to its bottom. What each strand mirrors, lets through
  and mirrors inside follows "Light Scattering from Human Hair Fibers" (Marschner et al., 2003), in the short form of
  "Physically Based Hair Shading in Unreal" (Karis, 2016). **Backlit** is how much light shines through, and **Scatter** how
  much gets around among many strands. Path tracing follows that light itself, so it adds less of Scatter.
- **Anisotropy** stretches what is mirrored along the image on the surface, or across it below 0, as on brushed metal.
  Light from all around isn't stretched in realtime.
- **Ambient Occlusion** darkens light from all around: the sky's and what bounces. Lamps and the sun stay as they are. Path
  tracing finds the shade of real corners by itself, but not that of cracks which are only in an image, so it uses it too.

What these need is in one more texture of 64 bits for each pixel, 16 MB at 1920×1080. It is only made if a material in
the scene needs it. **The speed on the M1 Max is not measured yet.**

### See-through materials

**Blend Mode** of a material says what happens to what is behind it, as in Unreal Engine. Masked cuts holes. With
**Translucent**, **Opacity** is how much of its own color is there, and the rest lets through what is behind it, in the
color of **Transmittance**. **Refraction** is how much stronger light bends in it than in air: 1 is not at all, 1.33 is
water and 1.5 is glass. What is rough also blurs what is behind it. **Additive** adds its light to what is behind it, for
beams and holograms. **Two Sided** shows the back too, and then a thing is a thin shell without an inside, such as a
bubble, and bends nothing.

Path tracing follows light through such things. Realtime draws them one after another on the lit picture, the furthest
first, and looks up what is behind them in the picture (`src/shaders/glass.wgsl`). A test compares both
(`glass_looks_alike_in_realtime_and_path_traced`). Realtime leaves out:

- what isn't in the picture, for which it takes the sky and the light probes,
- shadows: see-through things cast none, and lamps shine on them through walls,
- the eight nearest sides see each other, but of those further away only what is solid,
- light of their own on other things: only path tracing finds their **Emissive Color**,
- parts seen through **Water**, if the middle of the thing isn't: when it is half in it, or at its edge,
- themselves in mirrors: `reflections` shows what is solid, and see-through things only behind water,
- that smoke, dust and sparks can be before it: it takes all of them for being behind.

Bounced light goes through them as through air, and so does `manylights`. They are drawn after fog, clouds and
particles, or before water if they are on its other side. Then both places have eight. Each of them needs a copy of the picture
and its depths, about 24 MB to read and write at 1920×1080. Without such a material in the scene it costs nothing. **The
speed on the M1 Max is not measured yet.**

### Subsurface scattering

Light gets into skin, wax and marble, and comes out next to where it went in, red light the furthest. That softens
shadows and small bumps on them. **Scatter Radius** of an object in the Inspector says how far it gets, up to 20 mm. A
material has it too, once its **Shading Model** is Subsurface. Skin has about 4 mm. With `subsurface`, the matte light of such surfaces is spread over 32
places in the picture, as in "Approximate Reflectance Profiles for Efficient Subsurface Scattering" (Christensen and
Burley, 2015). What is mirrored stays sharp. From far away it can't be seen, and then it is skipped.

Leaves are different: light shines through them. **Translucency** of a material whose Shading Model is Two Sided
Foliage, or of an object, says how much, and needs no technique. What glows has neither. New trees
and grass have 0.4. Those in scenes from before stay as they were.

Path tracing always shows it, and needs no technique: a path goes in at one point and comes out at another, found with a
ray, by the same profile. So it also shows light that comes around an edge that the picture doesn't show. Not in it: the
rays of bounced light. In realtime an ear in front of the sun doesn't glow red, because it is a surface with subsurface scattering or with light through it, not both. It
takes 16 MB at 1920×1080. It takes about 0.3 ms on the M1 Max where there is skin or wax, see "What every setting costs", so it is off in every preset but Cinematic. Switch it on in
the Render tab, or with `--with high+subsurface`.

### Depth of field and motion blur

With `depthoffield`, what is out of focus is blurred by as much as a real lens does. Each camera has an `Aperture`
and a `Focus Distance` in the inspector. At 0 it focuses on what is in the middle of the picture, as the view of the
editor always does, at f/2.8. Each blurred pixel mixes 48 others, and what is close covers what is behind it.

With `motionblur`, what moves is blurred, and so is everything when the camera moves. The shutter is open for
half of the time between two pictures. It is "A Reconstruction Filter for Plausible Motion Blur" (McGuire et al., 2012)
with 16 samples.

Both work on the finished picture after upscaling, and blur at most 31 pixels to each side. They skip squares of
32×32 pixels where nothing is blurred. They take about 90 MB together at 2560×1440, estimated from the sizes of their
textures. Path tracing has neither, and pictures that are saved have no motion blur, because nothing moves while
they are drawn. A saved picture is drawn at twice its size
and made smaller, so there the 31 pixels are half as many, and what is very much out of focus is sharper than in the
viewport. Depth of field takes 1.8 to 3.6 ms on the M1 Max and motion blur 0.9 to 2.1 ms, see "What every setting costs", so both are off in every preset. Switch them on in the
Render tab, or with `--with high+depthoffield+motionblur`.

### Contact shadows

A shadow map can't show the shadow of a pebble or a coin, because its texels are larger, and it has to look a
little above each surface. With `contactshadows`, the light is also followed for the last 20 to 30 cm in what the
picture shows, in 12 steps. It works for the sun, and for the two lamps with shadow maps. It needs no memory of its own.
In a test with 60 small things on the floor, compared with path tracing, the light was too bright in 333 squares of 4×4 pixels instead of 681.

Until 1 January 2027 it looked up to 1.5 m far and took everything for very thick, which turned grass and leaves nearly black:
in `outdoor` at 1280×720, FLIP from the path tracer went from 0.205 to 0.165 with less of both. Without contact shadows it
is 0.143, because the shadow maps know the shadows of grass better.

It only knows what is in the picture and not how thick things are, so shadows of what is hidden are missing,
and some can be too wide. It takes 0.2 to 1.6 ms on the M1 Max, see "What every setting costs", so it is off in every preset but Cinematic.
Switch it on in the Render tab, or with `--with high+contactshadows`.

### Automatic exposure

With `autoexposure`, dark places are shown brighter and bright ones darker, like an eye that gets used to the
light. It counts how bright the finished picture is in 160×90 places, leaves out the darkest 40% and the
brightest 5%, and moves the rest four fifths of the way to middle gray, so a night still looks darker than a
day. In the window that takes a second or two, and less when it gets brighter. Single pictures get the right
brightness at once. `Exposure` in the World tab counts on top of it, so scenes that were made with a high or low
exposure may need another one. It works with path tracing too. It takes 0.1 to 0.2 ms on the M1 Max, because it looks at
the same few places in a picture of any size. It is off in every preset. Switch it on in the Render tab,
or with `--with high+autoexposure`.

### Water

Water is a level surface with waves. Add it from the Add menu and scale it to the size of the pond or the sea.
What stands in it is seen through it, bent by the waves and in the color of the water the deeper it is, and it mirrors
the sky and what is in the picture. **Visibility Depth** in the Inspector is about how many meters one can see into it,
and **Waves** how high its waves are. The wind of the World tab makes them, so they are gone without wind.

It is drawn after the light and before fog, clouds and the lens, on a grid of 160 × 160 squares, or as a single square where the waves are too small to see. Short waves that
the grid can't show only turn the light, and ones smaller than a pixel make the mirror rough instead. Copies of
the picture and of its depths take 12 bytes a pixel, so 25 MB at 1920×1080. Without water in view it costs
nothing, so there is no technique for it to switch on.

Not in it: rays, so path tracing leaves water out. What is outside the picture isn't mirrored; the sky is there
instead. Only the sun and what is in the picture shine on it. Other lamps don't glitter on it. From below, it bends
what is above it, but nothing is tinted while the camera is under water. Things don't float, make no waves,
and fall through it. **The speed on the M1 Max is not known.** On a software graphics card, the tests check that it
is seen, moves only with the wind, and looks alike with `occlusion`, `virtualizedgeometry`, `virtualshadows`
and `reflections`.

### Particles: smoke, fire, sparks, dust, rain and snow

Add them from the Add menu. Smoke, fire and sparks come out of the object's box, and dust, rain and snow fill it. **Amount** is
how much there is, where 1 is usual, **Range** how high smoke, fire and sparks get, and **In Wind** how much the wind of the World tab
takes them along. What an object that moves gives off stays behind it as a trail. The Inspector's sections Particles, Timing,
Movement and Collision have the rest: bursts, a line behind each, size, color and opacity in the end, whirls, and what happens
where they meet something. **Preview** lets them move in the viewport without the game. Scripts call `burst()`,
`burst_at(place, way)` for sparks where something hits, `set_amount(amount)`, `stop_particles()` and `start_particles()`.

**Solved once, drawn at any time.** Most engines move particles on by a little in each picture. Here, formulas for
gravity, air and wind give the exact place of a particle at any time, and the graphics card works them out in each picture. The
only thing that no formula knows is what is in the way, so rays find that, and only once for each particle: when it is new, its
whole way with up to six bounces is followed and kept. That has three effects:

- The same moment always looks the same (but for volumes, see below), also when an animation is played backwards, in the Render Queue and in Path Traced.
- Collisions work with the meshes of the scene as they are, also behind the camera and out of the picture, and nobody has to place
  shapes for them. Rain and snow need one ray for each fall, from 100 meters above, so none falls under a roof.
- A new ray is only needed for new particles, after changes to what stands in the way, and about four times a second while something in the scene moves.

The processor only says which particles there are, as a few lines for each object. The graphics card places them, lights
them, sorts them by distance and draws them: up to 100,000 for each object and 262,144 in all, where one with a trail counts as eight. When there is no room for
more, every second one is left out where there are most of them and far from the camera first; the others stay as they are.
They are lit by the sun with its shadows, by the sky and by the 64 nearest lamps, and are drawn after the fog. Fire and sparks have
a lamp of their own, which flickers and lights what is around them (**Light**). Smoke and fire have no hard edge where they meet
something. Without them in the scene they cost nothing, so there is no technique to switch on.

**In Path Traced**, every particle is something that rays can hit. A ray stops at it as often as it hides what is behind it, so
nothing has to be sorted, and smoke throws shadows, shows in mirrors and glass, and is lit by light from everywhere.
The denoiser only knows surfaces, so it would take fire and sparks for noise. While it is on, they are drawn on its picture
without any noise: each particle is lit once with rays, and each pixel puts the nearest twelve that it sees in order.

**Smoke and fire as volumes.** With **Volume** in the Inspector, smoke and fire are air that flows instead of soft balls. Each
has a grid of up to 104 cells in height around it. In steps of 1/60 s, the graphics card carries heat and smoke along, lifts what is hot,
lets it whirl and finds the pressure that keeps air from piling up ("Stable Fluids", Stam, 1999, with the whirls of Fedkiw et al., 2001, and the
MacCormack step of Selle et al., 2008). A ray along each axis of a cell finds what is solid, so flames spread below a ceiling and smoke goes around
a beam. Sun, sky and lamps get into it through its own smoke. The four nearest are drawn like that, up to 40 times their height away. A grid of 80 × 104 × 80 cells takes about 43 MB, and **Detail** makes the cells finer. Each burst that a script asks for has a grid of its own. The others, and all in Path Traced, are particles. It can't be shown at any time at once: after a jump it burns for 2.5 seconds
first, so a picture only looks the same again if time went on in the same way. It throws no shadow on the ground in Realtime. **Not timed on a real graphics card.**

Not in it: in Realtime they cast no shadows, lamps shine on them through walls, and mirrors and water don't show them. Depth of
field and motion blur take them for a part of what is behind them, and so does upscaling, which can smear them a little. Leaves
and everything else with holes don't stop them, nor does what glows, and without a graphics card that follows rays, nothing does. There are no
images or meshes as particles yet. What rain and snow leave behind is below, under Wet ground and snow.
**The speed on the M1 Max is not known.**

### Decals

A decal puts its material on whatever is inside its box, such as dirt, cracks or a sign. Add one from the Add
menu, or drag it onto a wall, and it lies flat on that. An image dropped on a decal keeps its transparent
parts. Surfaces that face away from the decal's upper side stay as they are, and so does what glows.

Decals are drawn after everything else and before the light, so light, shadows and bumps work as usual, and
nothing is lit twice. That is one more render pass, and one copy of the directions of the surfaces, about 16 MB
at 1920×1080. Without decals in the scene it costs nothing, so there is no technique for it to switch on. Not in it: rays, so
path tracing leaves decals out, and bounced light doesn't get their color. A decal only brings its color, roughness, metal
and bumps, not the rest of its Shading Model, and on varnish it changes how rough the varnish is. **The speed on the M1 Max is not
measured yet.**

### Film look

The Look section of the World tab does what a film camera, its lens and the lab do to a picture: a film tone curve
(AgX), glow around bright things, contrast, saturation, warmth, tint, dark corners and grain.
Plain, Film, Warm and Bleak are ready-made. It is saved with the scene. New scenes and the examples are Plain, which
shows the light as before and costs nothing extra.

Glow is made from smaller and smaller copies of the picture. For exposure that gets used to the light, switch on
automatic exposure as well. The technique is called `film` and is on in every preset, so
`--with high-film` shows a scene without its look. Path tracing has the look too. A look takes about 0.8 ms on the M1 Max.

### What has nothing to do is left out

Many techniques need something in the scene to work on. Before each frame, `src/idle.rs` looks for those that can't change
the picture, such as fog without `Fog` and `Clouds`, subsurface scattering without skin or wax, or shadows while the sun gives no
light. They are left out as if they were switched off, and the Render tab says **0 ms, no effect** beside them, and why. One that had
something to do stays until the scene is edited, so that nothing starts anew each time fog comes and goes.

While the Render tab is open, it also shows how many milliseconds the graphics card works on each technique that has passes of its own.
For the others, and those that are off, it shows what was measured on the M1 Max, see "What every setting costs", or **Not timed yet**.
Red is the time that a technique takes, and green is the time that it saves.

**Measure Every Setting** in the Render tab finds out for the open scene: `src/setting_costs.rs` switches one after the other, and
compares the time of a whole frame with the usual settings right before and after it, as a graphics card gets slower when it gets
warm. Each time is the middle one of 7 frames. In scenes with a billion triangles or more, what could take minutes or too much memory keeps the number from the M1 Max.
On a slow graphics card, or while something else uses it, differences can be chance.

### Cheaper ambient occlusion and far shadows

- **GTAO** is worked out for every second pixel in each direction, a quarter of them, and spread to the others where they lie on the
  same surface. Lit by the sun and the sky only, at 1280×720 on a software graphics card, the usual difference from
  working it out for every pixel is 1.6 of 255 in `indoor`, where GTAO itself changes 10.5. In the grass of `outdoor` it is 7.4,
  where GTAO changes 26.4: as bright as before, but with more grain.
- **Thin things:** light comes in behind a blade of grass, which GTAO took for a wall. Since 1 January 2027 the horizon sinks again
  behind it, as the paper suggests. In `outdoor` at 1280×720 on a software graphics card, FLIP of High went from 0.165 to 0.143.
- **Far shadows:** the sun's shadow has four parts. While the camera moves slowly, the two far ones take turns, one in each frame.
  The largest difference from drawing all four was 0.2 of 255 in a flight through `outdoor`. They are all drawn when the scene is edited,
  the camera jumps or turns quickly, or everything stands still.

On the M1 Max, GTAO takes 0.7 to 1.1 ms now, see "What every setting costs". The results above are from before.

### World streaming

A large world can have more models than fit in graphics memory. With `streaming`, only the simplest version
of each stays there, so a distant tower never disappears. A detailed one comes once the camera is so close
that the simplest version would be wrong by more than half a pixel. All detailed models share up to 256 MiB,
and those that are needed least make room. At most 8 MB, or one model, comes in each frame, except right after it is switched on.

A row of 60 balls with about 19,000 triangles each, no two alike, at 160×90 and with a limit of 8 MB, on a software
graphics card. The difference is from 0 to 255:

| | Memory for meshes | Difference from all meshes |
|---|---|---|
| All meshes | 47 MB | |
| Streamed, at five places along the row | 9.5 MB | 0.2 at most |

It only helps with many *different* models, because copies of one share its mesh. The scene file is still
loaded as a whole into the computer's own memory. It only streams meshes, and
[virtual texturing](virtual-texturing.md) does it for images. Virtualized geometry keeps a
copy of all meshes, so with both on little is saved. Path tracing always has all meshes. On the M1 Max the test scenes are as fast with it, see "What every setting costs", so it is off in every preset. Switch it on in the Render tab, or with
`--with high+streaming`.

### Many Lights

Shadow maps cost up to six drawings of the scene for each lamp, so only two lamps have them. With `manylights`,
**Many Lights** in the Render tab, every lamp casts shadows, with one ray for each pixel however many there are.
It does the work of Unreal's MegaLights
([Narkowicz and Costa, 2025](https://advances.realtimerendering.com/s2025/index.html)), by mixing two ways:

- **Up to 256 lamps at one place**, the light without shadows is known exactly. Each pixel picks one lamp, more
  likely one that shines there brightly, and follows a ray to it
  ([Heitz et al., 2018](https://research.nvidia.com/publication/2018-05_combining-analytic-direct-illumination-and-stochastic-shadows)).
  That says which part of the light arrives. Where nothing is in the way there is no noise at all, because every ray says the same.
- **Where more overlap**, adding them all up would take longer than the rays. So 64 lamps are chosen for each block
  of the view, more often bright and close ones. A pixel looks at 8 of those, and at up to 16 that rays reached
  close by in the frame before. The ray then finds the light itself.

Earlier frames and neighbouring pixels make both smooth.

**Source Radius** of a lamp is the radius of what shines. Rays go to any place on it, so shadows are sharp where things touch
and soft further away, and highlights get larger. Path Traced does the same. New lamps have 10 cm, and those
of older scenes stay points. Shadow maps don't know the size.

### Spot and rectangular lamps

**Type** in the Inspector says where a lamp's light goes: everywhere, in a cone, or from one side of a rectangle, such as a
window or a screen. Blocks of the view that are beside a cone or behind a rectangle leave the lamp out
([Wronski, 2017](https://bartwronski.com/2017/04/13/cull-that-cone/)). Both shine forward, along -z, so scripts aim them with `look_along`.
**Show Lamp** hides the glowing ball or panel and keeps its light.

- **Matte light of a rectangle** is known exactly
  ([Heitz et al., 2016](https://eheitzresearch.wordpress.com/415-2/)).
- **What is mirrored of it** is found by bending all directions, so that it becomes matte light too. Heitz looks up how in two
  images of 64×64. Here it follows from a formula that is exact for smooth surfaces, and a table of 8×8 in the shader
  says how rough ones differ from it (`docs/glossy-light.py` makes it). So no image is needed, and the edges of a mirrored rectangle
  stay straight.
- **Shadows** are soft with Many Lights and in Path Traced, as with a Source Radius. Shadow maps only know the middle. They
  are only drawn for the sides of the cube that the light goes to, which is 1 of 6 for a cone of 40 degrees along an axis, and a lamp that
  only lights what is behind the camera leaves its place to another one.

Compared with adding up 90,000 places on the lamp, what a surface mirrors is on average off by 1 to 8% up to a roughness of
0.5, and by 3 to 14% above, with lamps that are close, large and partly below the surface. With the path tracer, see the test
`lamps_that_shine_one_way_look_path_traced`.

Not in it: pictures on a rectangle, profiles of real lamps (IES), and
brushed, coated and cloth-like surfaces and hair mirror a rectangle as if it was round.

Only the lamps' light at 320×180 after 40 frames of moving, compared with the path tracer, from 0 to 255, on a
software graphics card. Most of what is left are edges, which only the path tracer smooths there, and the path
tracer's own noise:

| Scene | Shadows | Difference |
|---|---|---|
| `night`, 160 lamps | None | 22.4 |
| | The two strongest lamps, with shadow maps | 8.0 |
| | Many Lights | 7.0 |
| `night`, lamps with a Source Radius of 0.5 | Many Lights, as if they were points | 21.3 |
| | Many Lights | 9.2 |
| `night` with 1,000 lamps in its streets | Many Lights | 9.5 |

What was tried with lamps spread over the streets of `night`. The times are for a whole frame on the software
card, so they only say which way is cheaper, and the path tracer had more samples than above (64 for 4,000 lamps):

| Lamps | Way | Difference | Time |
|---|---|---|---|
| 160 | All lamps, added up twice, as it was before | 6.6 | 70 ms |
| | All lamps | 6.6 | 64 ms |
| | All lamps, rays prefer lamps that were reached before | 6.6 | 68 ms |
| 1,000 | All lamps, added up twice | 6.2 | 152 ms |
| | All lamps | 6.2 | 136 ms |
| | All lamps, rays prefer lamps that were reached before | 6.2 | 347 ms |
| | Chosen lamps | 8.2 | 110 ms |
| | Chosen lamps, and those that were reached before | 7.8 | 119 ms |
| 4,000 | All lamps, added up twice | 7.6 | 547 ms |
| | Chosen lamps, and those that were reached before | 9.7 | 228 ms |

So knowing which lamps were reached, as MegaLights does, only helps where not all are looked at.

It needs ray queries. Previews of cameras use shadow maps instead. Where something moves, shadows are up to about 12 frames behind and a little blurry.
Small highlights on smooth floors, and on skin, get blurred where more than 256 lamps overlap. Surfaces right next to a large lamp, such as its post, stay too dark.
Smoke and glass show the light of lamps without these shadows, and fog has those of **Lamp Shadows**, if that is on too.
In a scene without lamps it does nothing and costs nothing.

On the M1 Max, which follows rays in software, a frame of `night` at 2560×1440 took the graphics card this many ms, on average over
runs that agreed within 1.5%. Measured on 1 January 2027, when High had no demand-driven probes yet:

| | High | High with Many Lights |
|---|---|---|
| Whole frame | 9.8 | 14.9 |
| Slowest 1% of frames, at least | 11.5 | 16.3 |
| Shadow maps of two lamps | 1.6 | not drawn |
| Rays to lamps | not needed | 2.8 |
| Smoothing the lamps' light | not needed | 5.4 |
| Lighting | 3.7 | 1.9 |

Smoothing costs more than the rays, so that is where to save time next. Places with more than 256 lamps are not measured there.
It is off in every preset, because a frame takes half as long again with it. Switch it on in the Render tab, or with `--with high+manylights`.

### HDR screens

`Render > HDR` shows what is brighter than white that way, if the screen can. The window then has 16 bits for each color (linear, where 1 is
the white of a page), and asks the system four times a second how much brighter it gets. Off at first.

- **Two pictures.** The usual one is made as always, for screenshots, previews and made-up frames. A second one for the window takes one more
  pass over the picture, and 8 bytes for each pixel (29 MB at 2560x1440).
- **Without film tones**, the Khronos tone mapper ends at the brightness of the screen instead of at 1. It changes nothing below 0.76.
- **With film tones**, AgX ends at white by design. What is brighter than white in the scene gets brighter again, by more the brighter it is.
- **Limit**: eight times white, or the sun would be hard to look at on a dimmed MacBook Pro, which allows 16 times. `HDR Highlights` sets a lower one, because some monitors
  promise more than they can show.
- **Frame Generation** makes frames up from the usual picture, so in Realtime nothing is brighter while it does. The same goes for the path tracer on the
  processor.
- **Linux** has none: `wgpu` 31 can't tell there how bright a screen gets.

In `night` with a screen four times as bright as white, lamps reached 3.5 times white, and 4 times with film tones. Medium tones were off by 0.26 of
255 from the usual picture, which is what rounding to 8 bits does. Checked by reading the pictures with a program that stands in for a graphics
card: nobody has looked at it on an HDR screen yet, and it wasn't timed on a real graphics card. Colors outside of sRGB are not used.

### Wet ground and snow

Rain and snow around the camera leave something on all that lies below the sky (**Settle** in the Inspector, on for new ones), and **Wetness** and **Snow** in the World tab do the same without them. Both are off in scenes from before.

- **Wet** surfaces are darker and smoother, the more so the rougher they are, because water fills their pores. Level ground gets puddles, with rings where drops fall.
- **Snow** lies first on what is level, then on slopes, with an uneven edge. It has no thickness: for prints in it, use Soft Ground.
- Rain that starts later takes about 12 seconds to make things wet and 90 to dry, snow 60 to settle and 180 to melt. It follows from the time alone, so a moment always looks the same.
- **Below roofs** it stays dry. Realtime keeps a map of the highest thing at each place around the camera: 3 × 256 × 256 cells of 0.25, 1 and 4 meters, for 1.5 MB. Rays look at a sixteenth of it again in each picture. Without a graphics card that can trace rays, everything counts as below the sky.
- It is put on the finished surfaces before they are lit, so it works with all materials, decals, far trees and virtualized geometry at once. What rays hit (reflections, bounced light, Path Traced) looks up to the sky by itself.
- Only what stands still counts as a roof, or people and cars would leave bare ground behind them. They get wet evenly, without puddles, and snow lies evenly on them, because a pattern would slide over them.
- Leaves keep nothing dry. Glass, water and what glows stay as they are, and rain in a box of its own (without Follow View) makes nothing wet.
- **Measured** on the software card, in a scene with a roof: the picture is 3.5 (wet) and 5.0 (snow) of 255 away from Path Traced. Not timed on a real graphics card yet.

### Soft ground

With **Soft Ground** in the inspector, feet, balls and crates press into an object or a terrain while the game plays, up to 15 cm deep: snow, sand, mud.
Stop makes it smooth again.

- **A list of marks, and a map of those near the camera.** Each step, and each place where something lies or rolls, is one mark of 32 bytes. A
  compute shader presses the marks into a map of 2048 x 2048 squares of 2 cm (16 MB, only made if something is soft). It follows the camera.
  The list remembers up to 40,000 marks, so tracks are still there after a long walk.
- **Depth without more triangles.** Each pixel follows its ray into the map, in up to 12 steps and 4 finer ones, as in relief mapping. So
  a print has walls that hide each other, the images of the material follow it, and the edge around it rises a little. Path Traced does the same.
- **Most of it costs little**, because 64 x 64 cells say where anything is at all. Without soft ground, the shaders are the same as before.
- **Footprints come from the animation**: one when a foot comes down, as with the sound of steps. Without an animated model, the ready-made player leaves one
  for each 0.7 m.

- **Things stand in it**, half as deep as it is soft, because physics takes its surface to be lower. The flat picture of the ground hides what is
  below, as snow does. All the way down, it would hide whole shoes.
- **Scripts** press more: `press(from, to, width, depth)` makes craters, and the tracks of what has no feet and isn't moved by physics.

Limits: marks fade out between 13 and 19 m from the camera. The mesh stays flat, so outlines are straight, and the walls of prints throw no shadow into them.
A mark has no height: on a soft bridge above soft ground, steps show on both. Nothing fills them again, everything sinks in equally whatever it weighs, and only
the upper sides of things are soft. Rays and shots of scripts hit the lower surface.

In a test picture Path Traced was 1.9 of 255 away from Realtime, and 6.2 from the same ground without marks. It wasn't timed on a real graphics card.

### Methods for path tracing

**Method** in the Render tab chooses how **Path Traced** follows light. The
[website](https://anilcharles.github.io/Maximus/docs/#methods) explains each for people who use the editor:

- **Brute Force** works like Blender's Cycles: every path finds its own way, and aims at the sun, a lamp
  and the bright parts of an HDRI at every surface. It is the default, and the reference pictures use it.
- **ReSTIR GI** lets pixels share the bounced light they find with their neighbors and the next sample
  ([Ouyang et al., 2021](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing)).
  Corners can be a little too dark until 40 samples. From then on nothing is shared any more. The
  limit for Indirect light also counts for what the first bounce finds.
- **Light Cache** keeps how bright places are in a table, as NVIDIA's SHaRC does, and ends paths at the
  second surface if the light there is known. Light is only about right near edges and thin walls,
  and can bounce more often than Bounces allows.

The difference from Brute Force with 384 or 512 samples, from 0 to 255, without a denoiser, at 240×136 on
a software graphics card. The time is for all samples, and varied by up to a fifth between runs:

| Scene | Samples | Brute Force | ReSTIR GI | Light Cache |
|---|---|---|---|---|
| indoor | 16 | 24.0 in 0.81 s | 16.1 in 0.91 s | 21.2 in 0.67 s |
| indoor | 64 | 14.5 in 3.2 s | 12.1 in 3.8 s | 12.3 in 2.5 s |
| night | 16 | 8.4 in 1.1 s | 6.4 in 1.2 s | 8.4 in 1.2 s |
| outdoor | 16 | 8.9 in 4.1 s | 9.3 in 4.4 s | 8.9 in 4.2 s |

The same while the camera and the lamps move, at 320×180 with one path for each pixel:

| Scene | Denoise | Brute Force | ReSTIR GI | Light Cache |
|---|---|---|---|---|
| indoor | off | 48.7 | 29.0 | 43.2 |
| indoor | on | 15.7 | 16.2 | 15.5 |
| night | off | 20.9 | 16.0 | 21.4 |
| night | on | 9.8 | 9.9 | 9.8 |

- With **Denoise** on, ReSTIR GI gains nothing while something moves: neighbors that share light are
  alike, which the denoiser can't tell from the scene.
- Aiming at the bright parts of an HDRI, with one small bright place in a dark sky, took the
  difference with 16 samples from 46.4 to 4.9. Each sample took 2.5 times as long in that simple scene.
- ReSTIR GI takes 64 bytes for each pixel, 225 MiB at 2560×1440 by calculation. Light Cache takes 5 MiB.
- **None of this is measured on the M1 Max yet.**

Built and left out: path guiding, which learns from which sides light comes. With 64 samples it took
`indoor` from 14.5 to 13.1, but each sample took about 28% longer, so it was no better for the same time. In
`night` and `outdoor` it also gained less than it cost.

Not built, because they don't fit: bidirectional path tracing and photon mapping are for caustics, such
as the bright spot behind a glass ball. Here, see-through things only color and weaken the light of lamps and the sun. Metropolis light transport follows each path from the last one,
which a graphics card with thousands of paths at once is bad at, and its noise comes in blotches.

To measure it again, with `SCENE` as indoor, night, outdoor or sky:

```sh
SCENE=indoor cargo test --release the_methods_can_be_compared -- --ignored --nocapture
```

### Denoiser for path tracing

Not one of the techniques, but what makes **Path Traced** usable while something moves. It keeps light
from earlier frames, follows it as surfaces move, and blurs what is still rough without crossing
edges, after [SVGF](https://cwyman.org/papers/hpg17_svgf.pdf). Matte and glossy light are kept apart, without
the color of the surface.

In a picture that starts from one path for a block of pixels, as while a large window plays, the blur only looks at every other pixel of every other
row, and the picture is made whole again along the edges of the surfaces. Mirrors stay sharp.

The difference from the path-traced reference, from 0 to 255, after playing 20 frames with a moving
camera and moving lamps. At 320×180, against 64 samples, on a software graphics card:

| Scene | Paths | Without | With |
|---|---|---|---|
| indoor | 1 for each pixel | 48.7 | 15.8 |
| indoor | 1 for each 4×4 pixels | 52.0 | 17.6 |
| night | 1 for each pixel | 20.9 | 10.2 |
| night | 1 for each 4×4 pixels | 25.0 | 11.6 |

How much the blotches in `indoor` change from one frame to the next, from 0 to 255: how much the
difference from the reference, averaged over squares of 8×8 pixels, changes. Same setup:

| Paths | Blur at full size | Blur at half size |
|---|---|---|
| 1 for each pixel | 1.67 | 1.67, as it stays at full size |
| 1 for each 4×4 pixels | 2.71 | 2.37 |

Giving the history what the first blur found, as SVGF does, was tried and left out. It calmed the
blotches by about 4% more, and took the difference from the reference in `night` from 12.1 to 13.0 with 4×4 blocks in that trial.

The blur at half size also costs some accuracy in busy scenes (about 4 to 5% in `outdoor` and `stress` in
a trial with 4×4 blocks) and in a paused picture until the exact one takes over (`night` after 66 frames:
8.3 instead of 7.7).

Its textures take about 340 MiB more graphics memory at 2560×1440, by calculation.

The reference still has noise of its own, which is part of every number. The values with 4×4 blocks were measured on the software card only. Before the blur was made half as large, the M1 Max gave the same numbers, to within 0.1.

**On the M1 Max it takes 5.4 ms** of graphics card time for each frame at 2560×1440 that starts from blocks, the middle of five
runs from 5.29 to 5.45 ms on 30 December 2026. With the blur at full size it took 11.9 ms (11.82 to
12.10 ms). Firefox and a virtual machine were running. That is without following paths, which may take
another 12 ms while something moves. Walls still look blotchy while `indoor` plays. How smoothly it moves was not measured.
To measure it again:

```sh
cargo test --release the_denoiser_can_be_timed -- --ignored --nocapture
```

### Path tracing on the processor

**Device** in the Render tab lets the processor follow the light instead of the graphics card, as in Cycles. It is not
a second path tracer: a program that stands in for a graphics card runs the same shaders. On Windows that is WARP,
and elsewhere lavapipe. So every method, material and light works, and nothing has to be written twice.

It has a thread, a renderer and a copy of the scene of its own, and hands finished pictures to the window. The window
stays on the graphics card and goes on drawing. In the test `the_processor_draws_what_the_graphics_card_draws`, on a
computer where lavapipe also stands in for the graphics card, no pixel differs.

- A path tracer written in Rust would run everywhere without a library. But it would need every material node, light, sky and
  method a second time, and the two would drift apart.
- A Mac has no program like this. `wgpu` asks every Vulkan driver there for an extension that lavapipe doesn't have, so
  `src/processor.rs` leaves it out.
- lavapipe reads at most 128 MiB from one buffer. That is enough for the samples of 3840×2160 pixels.

### Denoiser for pictures that stand still

While nothing plays or moves, **Path Traced** uses [Open Image Denoise](https://github.com/RenderKit/oidn) 2.5.1 (Apache 2.0), which has
learned what pictures look like. It needs no earlier frames, but takes too long to use while playing.
It runs at 4 samples, whenever they have doubled, and at the end. The **Denoising** group of the Render
tab chooses when it starts, how carefully it works, what it knows besides the light, how much of its
picture is shown, and whether it runs on the graphics card.

The difference from a path-traced picture with 256 samples, from 0 to 255, at 480×270 on a software
graphics card:

| Scene | Samples | Without | Denoiser of Path Traced | Open Image Denoise |
|---|---|---|---|---|
| indoor | 16 | 24.3 | 12.9 | 9.1 |
| indoor | 64 | 15.3 | 11.8 | 8.1 |
| night | 16 | 8.3 | 5.4 | 3.2 |
| night | 64 | 5.1 | 5.2 | 2.7 |

These were made from finished pictures, before the library was built in, and without guides. The picture with 256 samples
still has noise of its own, which is part of every number.

- It also gets the color and the normal of every surface, averaged over the same samples as the light.
  Those from the renderer made a scene with leaves and grass worse (5.3 instead of 4.5, and 5.8 without
  the denoiser), because their edges are jagged.

What these guides change, with 16 samples at 320×180, compared with 64 samples of the reference:

| Guides | Prefilter | indoor | night | outdoor |
|---|---|---|---|---|
| None | | 13.5 | 5.0 | 7.0 |
| Albedo | Accurate | 13.6 | 5.0 | 7.6 |
| Albedo and Normal | None | 13.5 | 4.9 | 6.7 |
| **Albedo and Normal** | **Fast** | 13.6 | 5.0 | **6.6** |
| Albedo and Normal | Accurate | 13.6 | 5.0 | 7.4 |

- Fast is the default, because it was best with leaves, and only needs one filter. Accurate cleans the
  guides first, which blurs leaves when there are few samples. None of these scenes has textures from images.
- With Accurate, the qualities Balanced and Fast were at most 0.3 worse than High.
- Fine textures far away get blurry with few samples.
- The library is about 50 MB. Only its parts for the processor and for Apple's graphics cards come along.
- **What it costs on the M1 Max is not measured yet.**

### Block compression of textures

Textures of imported models are stored as BC7, which graphics cards read directly. Measured with five
models from [Poly Haven](https://polyhaven.com), with 15 textures of 2048×2048, on a software graphics card:

| | Before | With BC7 |
|---|---|---|
| Graphics memory of the textures | 320 MiB, by calculation | 80 MiB, by calculation |
| Growth of the graphics memory when they were added | 314 MiB | 74 MiB |
| Memory of the whole program | 843 MiB | 356 MiB |
| Reading the five models, with 4 processor cores | 0.8 s | 3.9 s |

The usual difference between the two pictures in Realtime was 0.6 of 255. The compressed
textures were 41 dB (bumps) to 50 dB (roughness and metal) from the originals. Slower settings of the
compressor took 3 to 4 times as long and gained less than 1 dB.

Without [virtual texturing](virtual-texturing.md), all textures of a scene share 1 GiB. Before, more than 48 of them at 2048×2048 were made smaller. Now
that starts at more than 192. Without BC7, a graphics card gets plain pixels, so there the limit and the
graphics memory are as before.

Compressing takes about 0.2 s for each texture of 2048×2048 with 4 cores, and about four times as long
for the largest, 4096×4096. The result is kept in a file, so that only
happens the first time: after that, the five models take 0.6 s. The files take 8 GiB at most, and the
ones that weren't used for the longest time are deleted first. **The speed on the M1 Max is not measured yet.**

### Every technique in a large landscape

A snowy landscape 131 km wide with forests, grass and a lake, on an Apple M1 Max at 2056 x 1290, with
`--compare` and **High**. Each number is how long a frame takes in ms, without and then with the technique,
as the middle of three runs, or of two in some of the older rounds at the lake. Compare only within a row:
the same settings took up to a third longer in some rounds, and it is not known why. For `manylights`,
"without" is from other rounds, because its own had pauses while the world for rays was made again.

**The times in brackets are not valid.** The camera moved 78 m to the side and into a hill, and saw the forest
from below the ground. They are kept to show what was measured, and say nothing about moving at the lake. So
these rested only on them, and are open again:

- How much `impostors`, `lod`, `occlusion`, `demandprobes`, `gi`, `shadows` and `upscaling` change while moving
  there, and that `virtualizedgeometry` and `wind` hardly do.
- That `virtualshadows` are much slower there while moving. At the start, they cost 8 ms while still.
- How much slower `virtualtexturing`, `manylights` and **Cinematic** are there while moving. While still, they
  are slower too.

That `streaming` is much slower there while moving was measured again, and is true: see the last table below.
Times at the start, and at the lake while still, are valid.

| Technique | Start, still | Lake, still | Lake, moving | Else |
|---|---|---|---|---|
| `upscaling` | 75 → 33 | 95 → 59 | (123 → 75) | |
| `occlusion` | 51 → 37 | 94 → 62 | (102 → 83) | |
| `lod` | 46 → 37 | 339 → 62 | (723 → 83) | |
| `impostors` | no difference | 71 → 62 | (208 → 83) | |
| `demandprobes` | 36 → 33 | 79 → 58 | (88 → 77) | |
| `gi`, with `demandprobes` | 32 → 33 | 50 → 59 | (71 → 76) | |
| `shadows` | 30 → 33 | 47 → 59 | (58 → 78) | |
| `clusters`, `gtao`, `lampshadows` | no difference | no difference | (no difference) | |
| `virtualizedgeometry` | 33 → 32 | 59 → 51 | (no difference) | 1.7 GB more memory |
| `streaming` | 33 → 31 | 59 → 50 | (78 → 139) | 1.1 GB less memory, but far hills lost detail |
| `virtualtexturing` | 37 → 39 | 62 → 68 | (83 → 92) | 0.4 GB less memory |
| `virtualshadows` | 33 → 41 | 59 → 58 | (78 → 124) | |
| `manylights` | 33 → 33 | 58 → 109 | (76 → 97) | 3.7 GB more memory |
| `wind` | 43 → 43 | 68 → 68 | (81 → 84) | |
| MetalFX → our own upscaler | 32 → 32 | 57 → 57 | (78 → 75) | |
| `scale80` | 36 → 38 | 58 → 62 | (80 → 87) | |
| **High** → **Cinematic** | 43 → 48 | 66 → 74 | (81 → 96) | |

`volumetrics`, `contactshadows`, `reflections` and `subsurface` cost up to 3 ms. Without `culling`, a single
frame took 68 s, so `--compare` refuses that in large scenes.

These were measured one on top of the other, the programs taking turns, as the middle of six runs. Each row
includes those above it:

| | Start, still | Start, moving | Lake, still | Lake, moving |
|---|---|---|---|---|
| Before | 32 | 36 | 59 | (76) |
| The sun's shadow map is kept while nothing in it changes | 29 | 34 | 46 | (76) |
| Small plants only in the finest part of it that has them | 29 | 34 | 46 | (74) |
| Noise finer than a pixel is left out | 25 | 31 | 42 | (71) |

The one for small plants is taken out again: it made the shadow maps less than 1 ms faster. That was measured
with the camera in the hill.

`streaming` then brought only the versions of a mesh that are needed, instead of whole ones. With it on:

| | Start, still | Start, moving | Lake, still | Lake, moving | Graphics memory |
|---|---|---|---|---|---|
| Whole meshes | 28 | 32 | 94 | (147) | 3.0 GB |
| Needed versions | 26 | 32 | 108 | (126) | 3.0 GB |

Without `streaming` it is 4.1 GB. Needed versions look the same as no streaming at the start, but far hills at
the lake still lack detail. At the lake the processor was busy for 58 ms in each frame, also while
the camera stood still. That streaming never settled was part of it: see below. The table
further up has 50 ms for the lake, because that older test loaded everything in its first frame.

Since then, the moving camera stays as high above the ground as it was. Three runs of each, by turns in one
program:

| | Start, still | Start, moving | Lake, still | Lake, moving |
|---|---|---|---|---|
| Before | 26 | 32 | 43 | 64 |
| All four below | 26 | 32 | 51 | 66 |
| Without the first | 26 | 30 | 51 | 72 |
| Without the second | 26 | 32 | 42 | 55 |
| All four, with `streaming` | 26 | 33 | 46 | 98 |

1. A part of the sun's shadow map that moves keeps what it has, and only what touches its new edges is drawn.
   **Kept:** 7 ms less at the lake while moving, 1 ms more at the start.
2. Rays for bounced light only see trees within 160 m instead of 300 m. **Taken out:** they took twice as long.
   The likely reason is that a ray that misses a tree goes on through the whole landscape.
3. Half as many probes in each frame. **Taken out:** no difference, measured with the 160 m.
4. Water looks for what it mirrors at half the size. **Taken out:** no difference, and mirrored trees were coarser.

`streaming` decides first what fits, so that it settles. That works in a test, where the version before never
settled. While moving at the lake, the processor is still busy for 37 ms in each frame.

Four more, again by turns in one program. These are medians, with the lowest and highest run, in ms. There
were three runs of each, but at the lake while moving only two of all but the first.

| | Start, still | Start, moving | Lake, still | Lake, moving |
|---|---|---|---|---|
| Before | 25.9 (25.7–26.8) | 32.4 (32.0–34.6) | 44.2 (44.1–44.7) | 58.1 (57.8–59.8) |
| 1. Plants in shadow maps wrong by up to 4 texels, not 2 | 26.2 (26.2–27.2) | 32.1 (31.8–33.1) | 43.7 (43.4–47.4) | 53.5 (53.5–53.6) |
| 2. Ground wrong by up to a drawn pixel, not half of one | 23.4 (22.7–23.7) | 28.8 (28.6–29.2) | 39.6 (38.0–40.2) | 55.0 (54.2–55.8) |
| The same, by up to two | 22.1 (21.4–22.2) | 28.1 (28.0–28.8) | 38.1 (37.4–38.7) | 52.3 (51.7–52.8) |
| 3. Impostors whose pixels cover up to 1.5 × 1.5 pixels | 26.2 (26.0–26.3) | 31.9 (31.8–32.0) | 43.2 (43.1–45.5) | 58.6 (58.2–59.0) |
| The same, up to 2 × 2 | 26.1 (25.7–26.6) | 32.1 (32.0–32.1) | 45.0 (43.5–45.2) | 57.6 (56.9–58.4) |
| 4. Near ground drawn from above once, and then read | 26.9 (26.3–27.6) | 32.8 (32.7–33.3) | 43.8 (41.0–44.4) | 58.3 (57.9–58.7) |

1. **Kept:** 4.6 ms less where the shadow maps are drawn again. The picture at the lake looks the same while the
   camera stands still. While it moves, no two runs look the same, so that was not compared.
2. **Off:** faster everywhere, but ridges and rocks far away lose small detail. `--compare` can still try it with
   `high~ground2`.
3. **Taken out:** not faster than the runs differ, and trees far away got thinner and blurred.
4. **Taken out:** not faster than the runs differ. It was six maps of 1024² texels around the camera, the finest
   with 1.5 cm for each. It only reaches about 245 m, and at the start the camera is too high above the ground for it.

They were not measured together. While the camera moves fast between trees, places whose probes are not lit yet
are too bright for a moment.

What is uncertain: a virtual machine and a browser ran on the same computer, and the rounds differ by up to
9 ms with streaming and 4 ms without. That `manylights` does nothing without lamps is not measured yet.

### Rejected or not tested

- **Virtualized geometry:** built, off in every preset. Not clearly faster, and distant trees get thinner: see
  [virtualized geometry](virtualized-geometry.md#speed).
- **Virtual texturing:** built, off in every preset. It takes less memory, and a frame takes 8 to 12%
  longer on the M1 Max: see [virtual texturing](virtual-texturing.md#memory-and-speed).
- **ECS, shader precompilation, variable rate shading:** not tested yet.

## How it is measured

- `cargo run --release --features flip -- --bench` draws at 2560×1440 to a texture, so the screen's
  refresh rate has no effect.
- Each run has 120 warm-up frames and 600 measured frames. Runs are repeated, up to 10 times, until
  the fastest 3 agree within 5%. If they never do, the result is marked as unsteady. Without this,
  another program using the graphics card made the same scene look up to 6 times slower.
- When several sets of techniques are measured, their runs take turns.
- `--scene` also takes files of saved scenes, such as `--scene outdoor,target/forest/forest.json`. The camera wanders
  around the place it was saved at.
- While times are measured, each frame waits for the one before it, so GPU times don't overlap. A very light scene may
  therefore run the graphics card below full speed, which makes its times look longer.
- Frames a second come from a run of their own, in which the next frame is prepared while the graphics card still
  draws, as in the window. With DLSS Frame Generation, "shown" counts made-up ones too, and GPU time leaves them out.
- GPU time is from the start of the first pass to the end of the last. Checked against a clock on
  the processor: the whole frame always took slightly longer than its GPU time, as it should.
- Passes can overlap on this chip, so the times of single passes don't add up. The cost of a
  technique is the difference in the whole frame with it on and off.
- CPU time covers recording and submitting a frame, not waiting for the graphics card, except on a Mac when rays are used
  and a character bends or a mesh is streamed in.
- FLIP is 0 for the same picture and 1 for the most different. It is the average of three frames.
- The reference shares the engine's materials, lights, sky and fog, so differences come from the
  techniques. It follows up to 8 bounces. It has no `volumetrics`, `wind`, `depthoffield`, `motionblur`, decals or water, so FLIP says
  nothing about the quality of those.
- Before measuring, plug the Mac in, turn off Low Power Mode and close other apps.

- To choose between options, add `--quick`: 120 frames for each run and one picture. Its results are
  marked and are not final.

## Known problems

- Ghosting, flicker and light leaking have not been measured.
- With the denoiser of **Path Traced**, shadows and reflections that move leave a short trail, and edges are not smoothed
  until a cleaner picture takes over. While nothing moves, fine details can get lost for as long as Clean Up is on.
- In **Path Traced**, ReSTIR GI can make corners too dark with few samples, and Light Cache is only about right near edges and
  thin walls. Brute Force has neither problem.
- In **Path Traced**, the edges of flat triangles can show where light ends on a round surface if the light comes from
  an HDRI, if the model is marked as seen from both sides or lets light through, or if it is made of very few triangles or has
  strong bumps. Elsewhere the sun and lamps don't show them.
- Only the two strongest lamps cast shadows. The others shine through walls, except with path tracing or
  with `manylights`, which is off in every preset.
- Bounced light follows a change within about a second, and reaches up to about 390 m from the camera.
  It needs a graphics card with ray queries. Previews of cameras and materials don't have it.
- With `demandprobes`, probes that the picture doesn't use keep older light, so turning the camera around
  quickly can show it for a moment.
- Where the camera gets to faster than the probes are lit, the even light of the sky stands in for them. So a dark room can be too bright for a moment.
- GTAO leaves faint streaks next to large objects, in `indoor` and in the demo, and grain in dense grass.
- Without MetalFX, or once it failed because the graphics card gave up on a frame, a shader of our own
  upscales (`src/shaders/upscale.wgsl`).
- Objects with **Emissive** are seen but light nothing. The lamp inside them does that, in the reference too.
  Materials with an **Emissive Color**, but not see-through ones in realtime, do light other things, with bounced light and with path tracing, which
  finds small ones only by chance: they give noise, and a lamp is better there.
- Leaves and grass in the test scenes let no light through, in the reference too. Imported ones and
  new ones in the editor do.
- Outside of path tracing, thick things that let light through are too bright, because the sky lights
  them from behind as if they were as thin as a leaf.
- The physical sky gives a level surface the right light to within 7%, but its horizon is bluer than a
  real one, and so is fog.
- Characters are bent on the graphics card in every frame and always drawn as whole meshes: virtualized geometry, impostors,
  streaming and displacement by a material leave them out.
  On a Mac, bounced light and other rays make moving characters slower: 10 of them cost an M1 Max about 2.5 ms more per frame at 1920 x 1080,
  measured when each frame still waited for their shapes.
  So in the window and while `--bench` measures, those more than 6 m from the camera take turns: in each frame, at most about 200,000 of
  their triangles are prepared for rays, fewer if they have many meshes, and the nearer ones have a turn more often. In a crowd of 74 with 23,000
  triangles each, one 25 m away waits about 20 frames. Until then, bounced light and the shadows of `manylights` show it in its last
  pose, in the right place. Other shadows, path tracing and saved pictures are exact. How much faster that is on a Mac was not
  measured yet. There, a frame doesn't wait for the new shapes either: rays hit the last one for a few more frames, also of
  characters nearby, and each character takes its ray data in graphics memory twice.
- Each character that moves by itself needs its own copy of its meshes. When those don't all fit, as with about 75 detailed
  ones on a graphics card with small buffers, the others share up to 16 copies for each look, animation and speed, each at
  another place in the animation (`src/crowds.rs`). Their cloaks and hair then don't swing, and a script can't change what they play.
  Those that have scripts, hold something, have swinging parts or play once get their own copy first. What a generator places
  always shares if it has an animation, and is then drawn as whole meshes too, so thousands of them can be slow.
  Without room for even one copy of each look, some stand still, and the log says how many.
- The test scenes have no textures. Imported glTF and FBX models and materials made of nodes can have them, but
  their speed was not measured.
- The sun's shadow is slightly soft in the reference, as the real sun's is. The engine's has the same
  softness at any distance.
- Low and Medium differ only in GTAO.

## Next steps

1. Measure the large landscape again with the test bench, and the forest.
2. Measure decals, water and particles. The built-in scenes have none, so name a saved one that has some.
3. Make virtual shadow maps draw less while the camera moves: they take 6.1 ms in `outdoor`.
4. Measure the methods of path tracing, as described in their section, also with an HDRI.
5. Make the smoothing of Many Lights faster, which takes 5.4 ms on the M1 Max, and measure it with more than 256 lamps in one place, in `indoor` and in `every-setting`.

To continue, make the reference pictures first (about 20 minutes). They are not in Git:

```sh
cargo run --release --features flip -- --reference --scene indoor,night,stress --samples 512
cargo run --release --features flip -- --reference --scene outdoor --samples 192
```
