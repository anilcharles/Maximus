# Virtualized geometry

Draws each part of a mesh only as detailed as can be seen, after
[A Deep Dive into Nanite Virtualized Geometry](https://advances.realtimerendering.com/s2021/Karis_Nanite_SIGGRAPH_Advances_2021_final.pdf)
(Karis et al., 2021).

It is off in every preset. Switch it on in the **Render** tab under **Large Scenes**, or start with
`--with high+virtualizedgeometry`. **Show Clusters** gives each cluster a color of its own.

## How it works

1. **Clusters.** Every mesh is cut into clusters of up to 128 triangles. Neighbouring clusters are
   simplified together, again and again, with `clusterlod.h` from meshoptimizer. Objects that play
   animations are not cut, and drawn whole. See-through ones are drawn with the other glass. A mesh that the
   editor shows for the first time is cut in the background, and drawn whole until that is done.
2. **Loose pieces.** Twigs, leaves and grass vanish if they are simplified as a surface. So each piece
   is simplified on its own, and then every second one is left out while the others grow to cover as
   much. This is "Stochastic Simplification of Aggregate Detail" (Cook et al., 2007).
3. **Choosing.** Everything is on the graphics card from the start. Compute passes pick, for every
   picture, the clusters that are in view and just exact enough: wrong by at most half a pixel. A
   cluster and its replacement are judged by the same numbers, so there are no cracks. With
   **Simpler Meshes Far Away** off, everything is drawn at full detail.
4. **Drawing.** The corners of the chosen triangles are written into an index buffer, so that a
   corner that several triangles share is only moved once. Three indirect draws put them into the
   G-buffer, so they are lit, shaded and upscaled like everything else.
5. **Tiny triangles.** Graphics cards are made for large triangles. Clusters fewer than 48 pixels wide
   are drawn by a compute shader instead, if the graphics card has 64-bit atomics. For each pixel it
   keeps the nearest triangle as one number, the depth above and the triangle below. Then one large
   triangle turns these numbers into the G-buffer. Clusters with holes,
   such as leaves, and ones that come too close to the camera are still drawn the usual way.

`maximus --gpu-info` says whether the graphics card can do step 5. Without it, step 4 draws everything.
To measure, `MAXIMUS_SMALL_CLUSTERS` sets another width than 48, up to 64, and 0 switches it off.
It takes 8 bytes for each pixel, 28 MiB at 2560 x 1440. If the graphics card allows no buffer that
large, as for very large screenshots, step 4 draws everything too.

With `impostors` on too, small, distant objects are drawn as flat pictures instead of clusters. With
`voxeltrees` on too, distant leaves are drawn as voxels instead, which keeps crowns from getting thin.

There is room for about 8 million triangles of solid meshes, 8 million seen from both sides and 32
million with holes, which takes up to 576 MiB, less on a graphics card with small buffers. If a view
needs more, only closer objects are drawn as clusters until it fits, and the others as whole meshes, which
looks the same. The distance grows again when there is room. Objects that are so far away that a version
with about 1,000 triangles is exact enough are always drawn whole, because clusters of them only take room. This
takes a few frames, so a saved picture of such a view can have holes. The log says when it happens.

## What the M1 Max allows

| | M1 (Apple7) | Effect |
|---|---|---|
| 64-bit atomics | No. The [first are in M2](https://developer.apple.com/metal/Metal-Feature-Set-Tables.pdf) | No step 5. The graphics card draws every triangle |
| Mesh shaders | Yes, but no indirect draws of them before M3 | Clusters are drawn with a normal indirect draw |
| Building ray tracing structures from clusters | Not in Metal or wgpu | Path tracing keeps whole meshes |

## Not in it

- Shadows of the sun and of lamps, bounced light and path tracing use the meshes as without it.
- Occlusion culling: clusters behind other things are drawn.
- Loading detail only when it is needed. All levels are in memory at once.

## Speed

It is not clearly faster than whole meshes. On an M1 Max at 2560 x 1440 and High, each number the middle
one of several runs:

| | Off | On |
|---|---|---|
| Forest, standing still | 47.6 ms | 45.6 ms |
| Forest, moving slowly | 45.5 ms | 44.6 ms |
| Forest, all graphics memory | 1490 MiB | 2224 MiB |
| Generated wood of 24,234 things, standing still | 12.3 ms | 13.2 ms |
| The same, moving slowly | 12.3 ms | 13.1 ms |
| The same, all graphics memory | 492 MiB | 583 MiB |

**The forest doesn't look right with it yet.** The crowns of distant trees get thinner, so that sky shows through
them, and 21% of the pixels change clearly. There was no room for all clusters after switching it on, which
made everything coarser for a while, but the crowns were also thinner once the detail was back. Its memory
is not given back when it is switched off.

On an RTX 5070 Ti at 2560 x 1440 and High, drawing tiny triangles with the compute shader (step 5) helps
only the scene with many dense meshes, and virtualized geometry is still not faster than whole meshes there:

| | Off | On, without step 5 | On |
|---|---|---|---|
| `stress` | 1.38 ms | 1.62 ms | 1.47 ms |
| `outdoor` | 2.82 ms | 2.84 ms | 2.82 ms |
| Forest | 13.25 ms | 12.58 ms | 12.74 ms |
| Fir Wood | 11.71 ms | 11.70 ms | 11.80 ms |

In `stress`, choosing and drawing clusters went from 0.49 to 0.32 ms. In the forests the compute shader
had almost nothing to do, probably because most of their triangles are leaves with holes. Widths of 24
and 64 pixels instead of 48 made no clear difference.

On the M1 Max, `stress` and `outdoor` were about 10% slower, measured before plants got their room for
32 million triangles. Compare with:

```sh
cargo run --release --features flip -- --bench --with high,high+virtualizedgeometry
```
