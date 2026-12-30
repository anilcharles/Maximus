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
   picture, the clusters that are in view and just exact enough: wrong by at most half a pixel. With
   **Simpler meshes far away** off, everything is drawn at full detail. A
   cluster and its replacement are judged by the same numbers, so there are no cracks.
4. **Drawing.** The chosen clusters are written into an index buffer and drawn into the G-buffer with three indirect draws, so that
   shared corners are only moved once, and they are
   lit, shaded and upscaled like everything else.

There is room for about 8 million triangles of solid meshes, 8 million seen from both sides and 32
million with holes, less on a graphics card with small buffers. If a view needs more, everything gets
coarser until it fits, and the log says so.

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

Not measured on a graphics card yet. Compare with:

```sh
cargo run --release --features flip -- --bench --with high,high+virtualizedgeometry
```
