<div align="center">

<img src="assets/logo.svg" width="112" alt="">

# Maximus

**A 3D game engine and editor, built in Rust.**

![Morning light in a misty fir forest, with ferns and a fallen trunk, path traced by Maximus](docs/images/forest.jpg)

[![Website](https://img.shields.io/badge/Website-FF7A00?style=for-the-badge)](https://anilcharles.github.io/Maximus/)
[![Docs](https://img.shields.io/badge/Docs-D95300?style=for-the-badge)](https://anilcharles.github.io/Maximus/docs/)
[![Results](https://img.shields.io/badge/Results-FFA033?style=for-the-badge)](https://anilcharles.github.io/Maximus/rendering/)
[![Discord](https://img.shields.io/badge/Discord-5865F2?style=for-the-badge&logo=discord&logoColor=white)](https://discord.gg/3tzEaXnjR2)
[![CI](https://img.shields.io/github/actions/workflow/status/anilcharles/Maximus/ci.yml?branch=main&style=for-the-badge&label=CI)](https://github.com/anilcharles/Maximus/actions/workflows/ci.yml?query=branch%3Amain)
[![Rust](https://img.shields.io/badge/Rust-2024-15161A?style=for-the-badge&logo=rust)](https://rustup.rs)
[![macOS, Windows, Linux](https://img.shields.io/badge/macOS_%7C_Windows_%7C_Linux-555555?style=for-the-badge)](CONTRIBUTING.md)

</div>

Maximus is at an early stage. It has an editor where you build a scene, model its objects, make
materials for them from nodes, light it, animate it with keyframes, let objects fall and collide, take
pictures of it with cameras, save it and play it. It imports 3D models with their textures, and draws
shadows, light that bounces, ambient occlusion and many lamps, with automatic detail and upscaling. A
rendering technique stays only after it is measured:
how long it takes, and how close it brings the picture to a path-traced one.

## Run it

Downloads for macOS (Apple silicon), Windows and Linux are on the
[releases page](https://github.com/anilcharles/Maximus/releases), starting with version 0.1.0. macOS
blocks the app the first time, because Apple hasn't checked it. Try to open it, then choose **Open Anyway**
in **System Settings > Privacy & Security**.

To build it yourself, install [Rust](https://rustup.rs) and a C++ compiler, then:

```bash
cargo run --release
```

This opens a start screen with your recent scenes and the examples. The examples are written in code
and stay as they are. To change one, open it and choose **File > Edit a Copy**.

On Linux, opening and saving scenes, and choosing a folder for pictures, also needs `zenity` or
`xdg-desktop-portal`. Most desktops come with one of them.

<img src="assets/screenshot.png" width="720" alt="The Maximus editor: a toolbar with Play on top, the objects on the left, a selected cube in the viewport, its properties on the right and assets below">

The forest at the top is path traced by Maximus. Its plants, rocks and ground are free models from
[Poly Haven](https://polyhaven.com) (CC0). To build the scene yourself, run `python3 docs/forest.py`,
which needs [Pillow](https://pypi.org/project/pillow/), and open `target/forest/forest.json`.

## 3D models

**File > Import 3D Model** adds a `.gltf` or `.glb` file to the scene, and so does dropping it on the
window. A file with several objects, such as a set of plants, becomes several objects. A saved scene
remembers where the file is, so keep the two together. It also remembers where you looked from.

- Used: color, normal, roughness and metal textures, and holes cut out by alpha, such as between leaves.
- Textures are compressed when a model is read (BC7), so they take a quarter of the graphics memory
  and look about the same. That takes a moment for each, but only the first time: the result is kept in
  `~/Library/Caches/Maximus` on macOS, `%LOCALAPPDATA%\Maximus\cache` on Windows and `~/.cache/maximus`
  on Linux (or in `$XDG_CACHE_HOME`).
  That folder takes up to 2 GiB and can be deleted at any time. Graphics cards that can't read BC7 get plain pixels. Those larger than 2048 pixels are made smaller first.
- Leaf translucency: light shines through materials that have the glTF extension
  `KHR_materials_diffuse_transmission`. Its strength is used, but not its image or its own color. A
  file that lists the extension under `extensionsRequired` can't be opened.
- Dull surfaces: `KHR_materials_specular` makes a material mirror less, as needles and dry leaves do.
  Its images aren't used, and of its color only the brightness.
- Left out for now: the file's own animations, glow, and see-through glass. Glass is drawn solid, or
  cut out where its color image is mostly clear.
- In the distance, plants whose leaves are cut out by alpha are drawn with fewer and larger leaves, which saves most of a forest's
  triangles. Models with holes that are in one piece, such as a wire fence, are always drawn in full.

Poly Haven's glTF downloads of plants leave out the alpha image, so their leaves look like solid cards.
They also don't say that light shines through the leaves. `docs/forest.py` shows how to add both.

## Sun and sky

The **Sun** and the **Sky** are objects in the Hierarchy. A scene has one of each: add them with **+**, hide
them or delete them. Without a Sun there is no sunlight. Turn the Sun with its height and direction, or with
the Rotate tool.

The Sky's **Source** says where it comes from:

- **Color:** two colors that you choose.
- **Physical:** the light of a clear day. Only the height of the Sun decides how bright and how warm it is,
  from noon to dusk.
- **HDRI:** a `.hdr` or `.exr` picture of a real sky. It lights the scene and shows in reflections. Choose
  one in the Inspector, or drop the file on the window. **Match to HDRI** on the Sun turns it to the
  brightest place.

Fog and exposure stay in the World tab.

## Controls

| Input | Action |
|---|---|
| Right mouse button, held | Fly: W A S D, Q and E for down and up, Shift for faster |
| Right click | A menu for what is under the mouse |
| Drag, or two fingers | Turn around the scene |
| Middle mouse, or Shift and two fingers | Move the view |
| Mouse wheel, or pinch | Closer or further away |
| Left click | Select. With Shift, add to what is selected or take out |
| Shift and drag | Select everything in a box |
| Q / W / E / R | Select / move / rotate / scale. Hold Cmd or Ctrl while dragging to snap |
| F | Look at what is selected, or at everything |
| Cmd or Ctrl A | Select all |
| Cmd or Ctrl D / Delete | Duplicate / delete the objects, or the selected keys |
| F2 / H | Rename / hide or show |
| Tab, or double click an object | Edit its mesh: points, edges and faces |
| K | Add a key for the selected object, in the **Animation** tab |
| Space | Preview the animation, while that tab is open |
| Shift Cmd or Ctrl P | Look through the selected camera and steer it, or stop |
| F9 | Save a screenshot of the viewport |
| F5 | Play in the viewport. Esc stops it and puts everything back |
| Shift F5 | Play in the full window |
| Drop a file on the window | Import a glTF model or an image, or open a scene |
| P, 1 to 9, 0 | In the full window: next preset, switch a technique on or off |
| M | In the full window: next of Realtime, Path Traced and Static |

The full list is in **Help > Keys and Mouse**. Y is up.

## Modelling

Select an object and press Tab, with the mouse over the viewport, to edit its points, edges and faces.
Tab again, or **Done**, goes back. Trees, grass, lamps, cameras and imported models can't be edited
this way.

| Input | Action |
|---|---|
| 1 / 2 / 3 | Points / edges / faces |
| Shift and click | Select more, or less |
| Drag with Q, or Shift and drag | Select with a box. With Q, hold Alt to turn around the scene |
| Double click an edge | Select the whole line of edges |
| W / E / R | Move / rotate / scale what is selected. Hold Shift while dragging to extrude it |
| Shift E / I / B | Extrude / inset / bevel: move the mouse, then click |
| C | Cut around the mesh |
| J / M | Connect / merge points |
| Delete | Delete the selected faces, or those at the selected points and edges |

The numbers of the last step, such as the width of a bevel, can be changed in the inspector. The
**Mesh** menu has the rest: subdivide, fill a hole, dissolve edges and flip faces.

## Materials

An object has a simple color, or a material that several objects can share. Materials are made of
nodes, and work like those in Unreal Engine.

<img src="assets/material-editor.png" width="720" alt="The Material Editor: a ball with bricks and moss on the left, the nodes it is made of in the middle, and the list of nodes on the right">

1. Select an object and choose **Material > New Material**. It opens in a tab next to the scene.
2. Drop a `.png` or `.jpg` file on the window, which adds a node that reads it. Images that are in
   **Assets** already can be dragged onto the nodes. Normal and roughness images are recognized by the
   name of their file.
3. Drag from **RGB** to **Base Color**. The ball shows it at once.
4. Press Enter, or **Apply**, to see it in the scene.

| Input | Action |
|---|---|
| Right click | Search for a node to add |
| Hold the key of a node and click | Add that node. The list on the right has the keys |
| Drag from a pin | Connect it. In an empty place, choose a node that fits |
| Alt and click a pin or a wire | Disconnect |
| C | Put a comment around the selected nodes |
| Enter | Apply |

A **Material Instance** looks like its parent, with other values for the parameters. Make one with
**Create Instance**, and change it in the inspector. **Masked** cuts holes. Drag a material from
**Assets** onto an object to put it there. A scene only remembers where images are, so keep them near it.

A material can use 8 different images. On a model, a
material covers all of its parts, and on a tree only the leaves. Lamps and cameras have no material.

## Animation

Open the **Animation** tab below the viewport and select an object. Press the red button, choose a time
on the ruler, and move, turn or recolor the object. That makes keys. Location, rotation,
scale, color, roughness, glow and the light of lamps can have keys. Drag keys to another time, and
right-click them to choose how a value goes on to the next key. While an object has a material, keys for
its color, roughness and glow do nothing. An imported model can move, turn and
change its size, but its colors can't have keys.

A scene can have several clips. Those with **In game** checked start when you play.

## Physics

Select an object and set **Body** to **Moving** in the Inspector. When you play, it falls and collides
with everything else, and **Stop** puts it back. All other objects stay in place or follow their own
motion and keys. Set **Body** to **None** for what others should go through. The status bar shows how
long a step of the physics takes. A moving object ignores its keys for location, rotation and scale
while you play. Others hit the triangles of an imported model or of an object that you modelled, also
where its texture is clear, but one that falls has no dents or holes. Physics doesn't notice keys that
change the size.

## Cameras and pictures

Drag a **Camera** from **Assets** into the scene, or choose **Create Camera Here** in the menu that says
**Perspective**. While it is selected, a preview shows what it sees. The pin keeps the preview open.

**Pilot** looks through the camera, and flying or turning then moves it. The orange frame is the edge
of its picture. In the Inspector, **Filmback** sets the shape of the picture and **Current Focal Length**
how much fits in it. A camera's location and rotation can have keys in the **Animation** tab.

- **F9** saves what the viewport shows, without the grid, handles and cameras. While you pilot, it saves
  what is inside the frame. **Render > High Resolution Screenshot** makes it up to 8 times larger, and
  as far as the graphics card allows, up to 67 million pixels.
  Larger screenshots and the Render Queue don't use a denoiser yet, so they can be grainier than the
  viewport.
- **Render Queue** in the toolbar saves a picture from each checked camera, in realtime or path
  traced, in the size you choose.

Pictures are PNG files in `Pictures/Maximus`, and never replace one that is there. The names and the way
it works follow Unreal Engine. Movies, depth of field and choosing a part of the viewport are left out for now.

## AI tools

An AI tool such as Claude Code can use the editor through the
[Model Context Protocol](https://modelcontextprotocol.io) (MCP): look at the scene, change objects, model
them, make materials, change the sky and animations, import 3D models and images, play, take pictures,
place cameras and render from them, change how the scene is drawn, and open and save scenes. You see what
it changes, and can undo changes to the scene. How the scene is drawn is remembered like your own choice,
and undo doesn't change it back.

Choose **File > Connect AI Tools**, or **Settings > AI Tools** on the start screen, turn it on, and paste
the copied command in a terminal. It is off until you do. Only programs on this computer that have the
key can connect. They can open and save scenes and save pictures in the folder of the open or last used
scene, or in `Documents/Maximus` if there is none, open scenes you used last, and import `.gltf`, `.glb`,
`.png` and `.jpg` files from anywhere.

## Updates

Once a day, Maximus asks GitHub for the newest version, and sends nothing about you or your scenes. When
there is one, a small notice shows in the menu bar and on the start screen. A copy from a
[release](https://github.com/anilcharles/Maximus/releases) downloads it when you choose **Update**, checks
that it is genuine, and installs it when you restart or quit. If the new version doesn't start, the one
before comes back. You can also go back yourself in **Settings > Updates**, where the daily check can be
turned off. A copy that you built from the source code only tells you, and you build the new one.

When a newer version saves a scene in a new format, it keeps the original next to it, such as
`Clearing (0.1.0).json`, for the version before.

## Presets

High is the default. Change it in the **Render** menu, which is remembered for next time. To try
another one without changing what is remembered: `cargo run --release -- --with ultra`.

| Preset | Drawn at | Ambient occlusion | Bounced light and lamp shadows | Slowest scene on an M1 Max, at 2560×1440 |
|---|---|---|---|---|
| Low | 50% | no | no | 7.5 ms |
| Medium | 50% | yes | no | 8.4 ms |
| High | 67% | yes | yes | 13.3 ms |
| Ultra | 80% | yes | yes | 15.4 ms |

Upscaling uses MetalFX, so on Windows and Linux every preset draws at 100%.

High and Ultra have bounced light and lamp shadows. Bounced light needs a graphics card with ray
queries. Without them, the sky lights rooms as if they had no roof. It uses probes around the camera,
up to about 40 m away, and follows a change within about a second. Shadows are cast by the two lamps
that light most of what is around the camera.

**Render > Path Traced** follows light as it bounces through the scene. The picture gets better while
nothing moves, up to 1,024 samples for each pixel. A denoiser hides most of the noise, also while the
game plays. It is a little soft, and quick changes of light leave a short trail. It fades out as samples
come in, and **Denoise** in the **Render** tab turns it off. **Static** draws one moment: the game
pauses, and Play goes on in the mode from before. It has a **Denoise** of its own, which uses [Open
Image Denoise](https://www.openimagedenoise.org) and stays on when all samples are in. The picture looks
clean after a few samples, but can lose fine details. If you build Maximus yourself, get that library
first with `./get-denoiser.sh`. The samples, bounces, clamping and more can be changed in the **Render**
tab next to the Inspector, and are remembered. They work like the ones of
[Cycles](https://docs.blender.org/manual/en/latest/render/cycles/render_settings/index.html) in Blender.
Both modes need a graphics card with ray queries and timers. The one in an M1 Max works from about 10 ms
on a sample in a new scene to about a second in `outdoor`.

## Measure it

```bash
cargo run --release -- --gpu-info   # what the graphics card supports
cargo run --release -- --scene night  # open an example
cargo run --release -- --open my.json # open a scene you saved
cargo run --release -- --reference --open my.json   # path trace a scene you saved
cargo run --release --features flip -- --reference  # make the path-traced pictures
cargo run --release --features flip -- --bench      # speed, and distance from those pictures
```

`--version` prints the version. The scenes are `demo`, `indoor`, `outdoor`, `night` and `stress`. `--help` lists every option
and technique.

Which rendering techniques are being tested, and the results so far:
[docs/rendering-experiments.md](docs/rendering-experiments.md).

## Code

| File | Purpose |
|---|---|
| `src/main.rs` | Window, input and main loop |
| `src/editor.rs` | What the editor does: commands, undo, selecting and moving |
| `src/editor_ui.rs` | The editor's menus and panels |
| `src/editor_windows.rs` | The start screen, settings and questions |
| `src/file_window.rs` | Asking for a file while the editor goes on drawing |
| `src/widgets.rs` | The editor's colors, fonts and controls |
| `src/icons.rs` | The editor's icons |
| `src/preferences.rs` | What the editor remembers: recent scenes and settings |
| `src/update.rs` | Finding, downloading and checking a new version |
| `src/install.rs` | Putting it in place, and the one before back if it doesn't start |
| `src/update_ui.rs` | How updates look |
| `src/document.rs` | A scene as it is edited and saved |
| `src/materials.rs` | Materials and images that objects share |
| `src/material_graph.rs` | The nodes of a material, and turning them into shader code |
| `src/material_editor.rs` | What the Material Editor does: every change to materials and images |
| `src/material_ui.rs` | The panels of the Material Editor, and materials in the inspector and assets |
| `src/graph_ui.rs` | The nodes in the Material Editor |
| `src/material_preview.rs` | The pictures of materials on a ball, a cube or a plane |
| `src/material_tools.rs` | What AI tools can do with materials |
| `src/physics.rs` | Objects that fall and collide while a scene plays |
| `src/animation.rs` | Clips, keys, and the values between them |
| `src/mcp.rs` | The server that AI tools connect to |
| `src/tools.rs` | What AI tools can do in the editor |
| `src/mesh_tools.rs` | How AI tools model |
| `src/timeline.rs` | The Animation tab: recording and editing keys |
| `src/camera.rs` | The camera: flying, and turning around a point |
| `src/cameras.rs` | Cameras in a scene: lens, piloting, previews |
| `src/camera_ui.rs` | The camera's menu, frame, previews and properties |
| `src/pictures.rs` | Screenshots and the Render Queue |
| `src/picture_ui.rs` | The windows for them |
| `src/mesh.rs` | Shapes, from cubes to trees |
| `src/foliage.rs` | Simpler versions of imported plants |
| `src/solid.rs` | A mesh that can be modelled, and what the tools do to it |
| `src/mesh_edit.rs` | Modelling in the editor: selecting parts of a mesh, and using the tools |
| `src/mesh_ui.rs` | How modelling looks |
| `src/model.rs` | Reading glTF models and their textures |
| `src/texture_cache.rs` | Compressed textures from earlier starts |
| `src/random.rs` | Repeatable random numbers |
| `src/scene.rs` | What a scene is made of |
| `src/scenes.rs` | The demo and the test scenes |
| `src/scene_data.rs` | A scene's data on the graphics card |
| `src/gpu.rs` | Connecting to the graphics card and listing its features |
| `src/gfx.rs` | Short ways to create `wgpu` things |
| `src/settings.rs` | Which techniques are on |
| `src/path_settings.rs` | How a path-traced picture is made: samples, bounces and more |
| `src/renderer.rs` | Drawing the scene with `wgpu` |
| `src/visibility.rs` | Choosing what to draw, on the graphics card |
| `src/shadows.rs` | The sun's shadow |
| `src/lamp_shadows.rs` | The shadows of the two strongest lamps |
| `src/probes.rs` | Light that bounces, in real time |
| `src/rays.rs` | What rays can hit, for bounced light and path tracing |
| `src/upscaler.rs` | Drawing small and upscaling with MetalFX |
| `src/window_target.rs` | Showing the editor and the scene in the window, and drawing previews and pictures |
| `src/ui_painter.rs` | Drawing the editor's interface with `wgpu` |
| `src/bench.rs` | Benchmark |
| `src/profiler.rs` | Timing each pass on the graphics card |
| `src/reference.rs` | Path tracing, for the editor and for pictures to compare with |
| `src/denoiser.rs` | Hiding the noise of path tracing while playing |
| `src/still_denoiser.rs` | Cleaning up static pictures with Open Image Denoise |
| `src/picture.rs` | Saving and comparing pictures |
| `get-denoiser.sh` | Downloading Open Image Denoise |
| `src/shaders` | What runs on the graphics card |
| `docs/forest.py` | Building the forest in the picture at the top |
| `site` | The website |

## Contributing

How to build, test and release: [CONTRIBUTING.md](CONTRIBUTING.md).

## Next steps

- [ ] Shadows for all lamps, and reflections of the scene, without path tracing
- [x] Loading 3D models with their textures
- [x] Textures on the built-in shapes, with a node editor
- [ ] Sound
- [ ] A small trench level to walk through
