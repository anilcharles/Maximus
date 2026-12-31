# Virtualized geometry

Draws each part of a mesh only as detailed as can be seen, after
[A Deep Dive into Nanite Virtualized Geometry](https://advances.realtimerendering.com/s2021/Karis_Nanite_SIGGRAPH_Advances_2021_final.pdf)
(Karis et al., 2021).

It is off in every preset. Switch it on in the **Render** tab under **Techniques**, or start with
`--with high+virtualizedgeometry`. **Show clusters** gives each cluster a color of its own.

## How it works

1. **Clusters.** Every mesh is cut into clusters of up to 128 triangles. Neighbouring clusters are
   simplified together, again and again, with `clusterlod.h` from meshoptimizer. A mesh that the
   editor shows for the first time is cut in the background, and drawn whole until that is done.
2. **Loose pieces.** Twigs, leaves and grass vanish if they are simplified as a surface. So each piece
   is simplified on its own, and then every second one is left out while the others grow to cover as
   much. This is "Stochastic Simplification of Aggregate Detail" (Cook et al., 2007).
3. **Choosing.** Everything is on the graphics card from the start. Compute passes pick, for every
   picture, the clusters that are in view and just exact enough: wrong by at most half a pixel. A
   cluster and its replacement are judged by the same numbers, so there are no cracks. With
   **Simpler meshes far away** off, everything is drawn at full detail.
4. **Drawing.** The corners of the chosen triangles are written into an index buffer, so that a
   corner that several triangles share is only moved once. Three indirect draws put them into the
   G-buffer, so they are lit, shaded and upscaled like everything else.

With `impostors` on too, small, distant objects are drawn as flat pictures instead of clusters.

There is room for about 8 million triangles of solid meshes, 8 million seen from both sides and 32
million with holes, which takes up to 576 MiB, less on a graphics card with small buffers. If a view
needs more, everything gets coarser until it fits, also with **Simpler meshes far away** off, and
finer again when there is room. If even 8 times as coarse doesn't fit, whole meshes are drawn. This
takes a few frames, so a saved picture of such a view can have holes. The log says when it happens.

## What the M1 Max allows

| | M1 (Apple7) | Effect |
|---|---|---|
| 64-bit atomics | No. The [first are in M2](https://developer.apple.com/metal/Metal-Feature-Set-Tables.pdf) | No software rasterizer. The graphics card draws every triangle |
| Mesh shaders | Yes, but no indirect draws of them before M3 | Clusters are drawn with a normal indirect draw |
| Building ray tracing structures from clusters | Not in Metal or wgpu | Path tracing keeps whole meshes |

## Not in it

- Shadows of the sun and of lamps, bounced light and path tracing use the meshes as without it.
- Occlusion culling: clusters behind other things are drawn.
- Loading detail only when it is needed. All levels are in memory at once.

## Speed

It is not faster than whole meshes. On an M1 Max, the forest took 38 ms for a frame without it and
41 ms with it, in the editor at High, while other programs were running. In the benchmark, `stress`
and `outdoor` were about 10% slower, measured before plants got their room for 32 million triangles.
Compare with:

```sh
cargo run --release --features flip -- --bench --with high,high+virtualizedgeometry
```
