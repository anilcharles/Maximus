# Virtualized geometry

A prototype that draws far fewer triangles where nobody can tell, after
[A Deep Dive into Nanite Virtualized Geometry](https://advances.realtimerendering.com/s2021/Karis_Nanite_SIGGRAPH_Advances_2021_final.pdf)
(Karis et al., 2021).

**Status: it works, and its speed is not measured yet. The engine doesn't use it.** It is only in a
build with the feature `virtualized-geometry`:

```sh
python3 docs/forest.py    # once, to download the forest
cargo run --release --features flip,virtualized-geometry -- \
    --virtualized-geometry --open target/forest/forest.json --out target/virtualized/forest
cargo run --release --features flip,virtualized-geometry -- \
    --virtualized-geometry --scene stress,outdoor --out target/virtualized/scenes
```

Each writes `report.md` and pictures. They draw the same view as the engine does today and with
clusters, lit by the sun and the sky only, without shadows, ambient occlusion and
upscaling. Today's way also reflects the sky, so its colors are a little greyer and it does slightly more
work. `--quick` measures fewer frames.

## How it works

1. **Clusters.** Every mesh is cut into clusters of up to 128 triangles. Neighbouring clusters are
   simplified together, again and again, with `clusterlod.h` from meshoptimizer.
2. **Loose pieces.** Twigs, leaves and grass vanish if they are simplified as a surface. So each piece
   is simplified on its own, and then every second one is left out while the others grow to cover as
   much. This is "Stochastic Simplification of Aggregate Detail"
   (Cook et al., 2007).
3. **Culling.** Compute passes pick the clusters that are in view and just exact enough. A cluster and
   its replacement are judged by the same numbers, so there are no cracks.
4. **Visibility buffer.** One indirect draw for solid clusters and one for the others, which look up the
   holes in their images. Each pixel only stores which triangle it shows. After
   [The Visibility Buffer](https://jcgt.org/published/0002/02/04/) (Burns and Hunt, 2013).
5. **Materials.** A compute pass finds what each pixel shows and lights it, once for each pixel.

## What the M1 Max allows

| | M1 (Apple7) | Effect |
|---|---|---|
| 64-bit atomics | No. The [first are in M2](https://developer.apple.com/metal/Metal-Feature-Set-Tables.pdf) | Nanite's software rasterizer can't be used. Unreal lists Nanite for [M2 or newer](https://dev.epicgames.com/documentation/en-us/unreal-engine/macos-development-requirements-for-unreal-engine), and Bevy's version needs 64-bit atomics on textures too |
| Mesh shaders | Yes, but no indirect draws of them before M3, and wgpu allows 1024 groups at a time | The graphics card can't choose how many to run. So the clusters are drawn with a normal indirect draw |
| Building ray tracing structures from clusters | Not in Metal or wgpu | Path tracing needs meshes of its own |

## What it draws

Counted at 1280×720 on a software graphics card. More pixels need more triangles. FLIP is the
distance from the same picture with all triangles, where 0 is the same.

| Scene | Triangles today | Clusters, wrong by up to 0.5 pixels | FLIP | Up to 1 pixel | FLIP |
|---|---|---|---|---|---|
| `forest`, 94.8 million triangles | 87.8 million | 12.7 million | 0.141 | 5.4 million | 0.187 |
| `stress`, 75.4 million | 1.05 million | 1.53 million | 0.011 | 0.77 million | 0.018 |
| `outdoor`, 5.8 million | 1.48 million | 1.43 million | 0.001 | 0.92 million | 0.005 |

- The trees and the grass of the forest stay full in the distance. FLIP is higher there because single
  twigs change, and without antialiasing each of them is only a few pixels.
- **Most of what the forest gains doesn't need clusters.** The engine has no simpler versions of plants
  whose images have holes. If it had them, made as in step 2 and one for a whole object, it would draw
  14.8 million triangles.
- In the engine's own test scenes, clusters gain little or nothing with the same limit of 0.5
  pixels, because the engine already has simpler versions of those meshes. In `stress` they draw more
  triangles, and come closer to full detail: today's FLIP is 0.019.
- Clusters need more memory: 147 MiB instead of 108 MiB for the geometry of the forest.

## Plan

1. **Measure on the M1 Max**, with the commands above.
2. **Simpler versions of plants in the engine**, made as in step 2 above. That is a small change, and
   also helps the sun's shadow.
3. **Clusters only if they are clearly faster**, for example with a single very detailed scan or a
   terrain. Then in this order:
   - occlusion culling of clusters in two passes, with the depth of the last frame
   - the G-buffer, motion and the sun's shadow from clusters
   - a tree to find clusters faster, smaller vertices, and loading detail only when it is needed
4. **Path tracing** keeps meshes of its own, because rays also hit what the camera doesn't see. Equal
   objects already share one, so the forest needs 2.4 million triangles, not 95 million. A version that
   is wrong by up to 10 mm needs 0.9 million. That can speed up the preview while moving. The finished
   picture uses all triangles.

## Known problems

- Not in it: occlusion culling, motion, shadows, lamps, reflections of the sky, animated materials.
- A cluster has room for 128 triangles when it is drawn, and those of plants are only about half full.
- The largest error of a thinned-out plant is a rule of thumb: 0.3 of the radius of its pieces.
