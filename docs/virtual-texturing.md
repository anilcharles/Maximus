# Virtual texturing

Keeps only the parts of images that can be seen on the graphics card, as detailed as they are seen.
The idea is from "Software Virtual Textures" (Barrett, 2008).

It is off in every preset. Switch it on in the **Render** tab under **Large Scenes**, or start with
`--with high+virtualtexturing`.

## What changes

| | Off | On |
|---|---|---|
| Largest image | 2048 pixels on each side | 4096 |
| Many images | All get smaller, until they fit in 1 GiB | All keep their size |
| Graphics memory for images | All pixels of all images | 22 KiB for each image, and up to 256 MiB for tiles |

Images of up to 4096 pixels are read from files either way, and stay in the computer's main memory.
Larger ones are made smaller.

## How it works

1. **Tiles.** Every image, and every smaller version of it, is cut into tiles of 128 x 128 pixels. A
   tile has 8 more pixels on each side from its neighbours, for filtering, and comes with a copy at half
   the size, to blend with. Images are compressed in blocks of 4 x 4 pixels, so tiles are copied
   without compressing them again.
2. **Asking.** While the G-buffer is drawn, each pixel writes down one tile that it needs. A compute
   pass turns that into a list with one bit for each tile, which the processor reads a few frames later.
   Only what is seen is asked for, not what is hidden behind something.
3. **Loading.** Up to 128 missing tiles are copied to the graphics card for each list, the coarsest first.
   There is room for 784 tiles at first (19 MiB), and twice as many whenever that is not enough. At
   256 MiB, new tiles take the place of those that nobody asked for the longest.
4. **Reading.** A table says where each tile is. If one isn't there yet, the next coarser one is used. The
   versions of every image from 128 pixels down are always there, so there are no holes.

If a view needs more than 256 MiB, everything gets coarser in steps of half a level until it fits, and
finer again when there is room.

These sizes are for BC7. A graphics card without it needs four times as much for each tile and image, so
fewer tiles fit.

A picture that is only drawn once, such as a screenshot or one from the Render Queue, waits for its tiles.

## Not in it

- **Path tracing** reads whole images of up to 2048 pixels, because rays hit places that no pixel
  asks for. While it is on, those take their memory as without virtual texturing.
- **Bounced light and decals** read the versions with 128 pixels, so a large decal looks blurry. So do
  the rays of `manylights`, which gives the shadows of leaves coarser outlines.
- **Shadows of leaves** use the tiles that are there, but don't ask for any. The shadow of a plant that
  is out of view can have a coarser outline.
- Loading tiles from files. All images are in main memory, compressed.

## Memory and speed

Five models from Poly Haven with 15 images of 4096 x 4096 pixels, drawn at 1280 x 720:

| | Memory for images |
|---|---|
| Off, with 2048 pixels | 80 MiB |
| On, with 4096 pixels | 39 MiB, for 1,014 of 20,460 tiles |

This was measured with the processor standing in for a graphics card, which doesn't change the memory.

On an M1 Max at 2560 x 1440 and High, each number the middle one of three or four runs:

| | Off | On |
|---|---|---|
| Forest, standing still | 47.4 ms | 52.0 ms |
| Forest, moving slowly | 45.3 ms | 49.0 ms |
| Forest, all graphics memory | 1490 MiB | 1290 MiB, 1333 after moving |
| 16 models with images of 4096 pixels, standing still | 6.8 ms | 7.5 ms |
| The same, moving slowly | 6.8 ms | 7.7 ms |
| The same, all graphics memory | 917 MiB | 813 MiB |

So **a frame takes 8 to 12% longer**, nearly all of it in the G-buffer, and no frame stood out while
tiles loaded in a slow move. No seams or missing tiles were seen, also on slanted surfaces. In a fast turn the
ground was slightly softer. `docs/forest.py` makes the forest. The test scenes have no images, so to time
this with `--bench`, name a saved one: `--scene target/forest/forest.json`.

Images with more than 2048 pixels cost more than before, **also with virtual texturing off**: about 21
MiB of main memory each instead of 5, and about four times as long to compress. Images of models are
only compressed the first time. Those files take 2 GiB at most, enough for about 95 images of 4096
pixels.
