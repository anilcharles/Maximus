<div align="center">

<img src="assets/logo.svg" width="112" alt="">

# Maximus

**A small 3D game engine in Rust that measures its own picture.**

![A forest clearing with tall grass, drawn by Maximus, with the shadows of the trees across it](docs/images/hero.jpg)

[![Website](https://img.shields.io/badge/Website-FF7A00?style=for-the-badge)](https://anilcharles.github.io/Maximus/)
[![Docs](https://img.shields.io/badge/Docs-D95300?style=for-the-badge)](https://anilcharles.github.io/Maximus/docs/)
[![Results](https://img.shields.io/badge/Results-FFA033?style=for-the-badge)](https://anilcharles.github.io/Maximus/rendering/)
[![CI](https://img.shields.io/github/actions/workflow/status/anilcharles/Maximus/ci.yml?branch=main&style=for-the-badge&label=CI)](https://github.com/anilcharles/Maximus/actions/workflows/ci.yml?query=branch%3Amain)
[![Rust](https://img.shields.io/badge/Rust-2024-15161A?style=for-the-badge&logo=rust)](https://rustup.rs)
[![macOS, Windows, Linux](https://img.shields.io/badge/macOS_%7C_Windows_%7C_Linux-555555?style=for-the-badge)](CONTRIBUTING.md)

</div>

Maximus is at an early stage. It has an editor where you build a scene, light it, animate it with
keyframes, give objects sounds, save it and play it. It imports 3D models with their textures, and
draws shadows, ambient occlusion and many lights, with automatic detail and upscaling. The editor
also shows bounced light. That and shadows for lamps are in no preset yet, and are being measured. A
rendering technique stays only after it is measured: how long it takes, and how close it brings the
picture to a path-traced one.

## Run it

Install [Rust](https://rustup.rs) and a C++ compiler, then:

```bash
cargo run --release
```

This opens a start screen with your recent scenes and the examples. The examples are written in code
and stay as they are. To change one, open it and choose **File > Edit a Copy**.

On Linux, Maximus needs the ALSA library to start, which most desktops have. Building it also needs
its headers (`libasound2-dev` on Debian and Ubuntu, `alsa-lib-devel` on Fedora). Opening and saving scenes needs `zenity` or `xdg-desktop-portal`. Most
desktops come with one of them.

<img src="assets/screenshot.png" width="720" alt="The Maximus editor: a toolbar with Play on top, the objects on the left, a selected cube in the viewport, its properties on the right and assets below">

![Fir trees around a clearing with tall grass and rocks, path traced by Maximus](docs/images/forest.jpg)

This forest is path traced by Maximus. Its plants, rocks and ground are free models from
[Poly Haven](https://polyhaven.com) (CC0). To build the scene yourself, run `python3 docs/forest.py`,
which needs [Pillow](https://pypi.org/project/pillow/), and open `target/forest/forest.json`.

## Write a game

A game is written in Rust, as plain data and plain functions:

```rust
use maximus::prelude::*;

fn setup(mut world: Commands) {
    world.spawn((Model::cube(), Material::color(1.0, 0.45, 0.1)));
    world.spawn(PointLight::new(800.0));
}

fn turn(time: Res<Time>, mut cubes: Query<&mut Transform, With<Model>>) {
    for mut cube in &mut cubes {
        cube.turn(45.0 * time.delta());
    }
}

fn main() {
    Game::new("Hello Cube").on_start(setup).on_update(turn).run();
}
```

```bash
cargo run --release -- new ../my_game   # make a game of your own
cargo run --example hello_cube          # or try one of the four examples
cargo run --example shooter
cargo run --example last_light          # a maze from the editor, with proven rules
cargo run --example boss_fight
```

[docs/WRITING_GAMES.md](docs/WRITING_GAMES.md) shows how, and [AGENTS.md](AGENTS.md) has the rules for AI
agents. Why it works this way, with measurements: [docs/API_DECISION.md](docs/API_DECISION.md).

## 3D models

**File > Import 3D Model** adds a `.gltf` or `.glb` file to the scene, and so does dropping it on the
window. A file with several objects, such as a set of plants, becomes several objects. A saved scene
remembers where the file is, so keep the two together. It also remembers where you looked from.

- Used: color, normal, roughness and metal textures, and holes cut out by alpha, such as between leaves.
- Left out for now: the file's own animations, glow, and light that shines through glass or leaves.
  Glass is drawn solid, or cut out where its color image is mostly clear.
- Models with holes have no simpler versions for the distance, so many of them are slow to draw.

Poly Haven's glTF downloads of plants leave out the alpha image, so their leaves look like solid cards.
`docs/forest.py` shows how to add it.

## Controls

| Input | Action |
|---|---|
| Right mouse button, held | Fly: W A S D, Q and E for down and up, Shift for faster |
| Drag, or two fingers | Turn around the scene |
| Middle mouse, or Shift and two fingers | Move the view |
| Mouse wheel, or pinch | Closer or further away |
| Left click | Select |
| Q / W / E / R | Select / move / rotate / scale. Hold Cmd or Ctrl while dragging to snap |
| F | Look at the selected object, or at everything |
| Cmd or Ctrl D / Delete | Duplicate / delete the object, or the selected keys |
| F2 / H | Rename / hide or show |
| K | Add a key for the selected object, in the **Animation** tab |
| Space | Preview the animation, while that tab is open |
| F5 | Play in the viewport. Esc stops it and puts everything back |
| Shift F5 | Play in the full window |
| Drop a file on the window | Import a glTF model, or open a scene |
| P, 1 to 9 | In the full window: next preset, switch a technique on or off |
| M | In the full window: pause for a path-traced picture, or go on |

The full list is in **Help > Keys and Mouse**. Y is up.

## Animation

Open the **Animation** tab below the viewport and select an object. Press the red button, choose a time
on the ruler, and move, turn or recolor the object. That makes keys. Location, rotation,
scale, color, roughness, glow and the light of lamps can have keys. Drag keys to another time, and
right-click them to choose how a value goes on to the next key. An imported model can move, turn and
change its size, but keeps its colors.

A scene can have several clips. Those with **In game** checked start when you play.

## Sound

Select an object and choose a `.wav` or `.ogg` file under **Sound** in the **Inspector**, or with
**Object > Choose Sound**. It plays while the scene plays, pauses with it and ends with **Stop**. It gets
louder as the camera comes near, and comes from the side where the object is.

- **Volume** is how loud it is right next to the object, and **Reach** how far away it can still be heard.
- **Repeat** starts it again whenever it ends.
- Hidden objects are silent. A saved scene remembers where the file is, so keep the two together.

To hear it, open [scenes/sound.json](scenes/sound.json) from the source code, press Play and fly closer to the ball. Without
a sound device everything else works, and the **Console** says that there is no sound.

## Presets

High is the default. Change it in the **Render** menu, which is remembered for next time. To try
another one without changing what is remembered: `cargo run --release -- --with ultra`.

| Preset | Drawn at | Ambient occlusion | Slowest scene on an M1 Max, at 2560×1440 |
|---|---|---|---|
| Low | 50% | no | 7.3 ms |
| Medium | 50% | yes | 8.3 ms |
| High | 67% | yes | 9.9 ms |
| Ultra | 100% | yes | 14.7 ms |

Upscaling uses MetalFX, so on Windows and Linux every preset draws at 100%.

In the editor, **Realtime** always has bounced light, and a game always plays in it. The light comes from
`probes`, or from `screengi` if only that is on. Its cost is not in the table above,
and `--with` can't turn it off there.

Not in a preset yet, but in the **Render** tab next to the Inspector:

| Technique | What it does |
|---|---|
| `lampshadows` | Shadows for the two strongest lamps |
| `probes` | Bounced light from a grid of probes, which follow rays through the scene without ray tracing hardware |
| `screengi` | Bounced light from what is in the picture. Not used while `probes` is on |

They work with every preset, such as `--with high+lampshadows+probes`.

**Render > Path Traced** is for editing and for clean pictures. It follows light as it bounces through
the scene. The picture gets better while nothing moves, up to 1,024 samples for each pixel. A denoiser
hides most of the noise until then. It is a little soft, and quick changes of light leave a short
trail. It fades out as samples come in, and **Denoise** in the **Render** tab turns it off. For a
picture of a moment in the game, choose **Path Traced** while it plays or is paused: the game waits, and
goes on in Realtime. Stop brings back the mode from before. The samples, bounces, clamping
and more can be changed in the **Render** tab next to the Inspector, and are remembered. They work like
the ones of [Cycles](https://docs.blender.org/manual/en/latest/render/cycles/render_settings/index.html)
in Blender. It needs a graphics card with ray queries and timers. The one in an M1 Max works
from about 10 ms on a sample in a new scene to about a second in `outdoor`.

## Measure it

```bash
cargo run --release -- --gpu-info   # what the graphics card supports
cargo run --release -- --scene night  # open an example
cargo run --release -- --open my.json # open a scene you saved
cargo run --release -- --demo         # play the demo room: colored walls and a moving lamp
cargo run --release -- --long-run 600 # time every frame of the room for 10 minutes, for both kinds of bounced light
cargo run --release -- --validate my.json           # check a scene file, and say what is wrong
cargo run --release -- --screenshot room.png        # save a picture. --open or --scene picks another scene
cargo run --release -- --reference --open my.json   # path trace a scene you saved
cargo run --release --features flip -- --reference  # make the path-traced pictures
cargo run --release --features flip -- --bench      # speed, and distance from those pictures
```

The scenes are `demo`, `indoor`, `outdoor`, `night` and `stress`, and the room in
[scenes/room.json](scenes/room.json), a scene file that people and programs can read and change.
Add `--frame-log times.csv` to write the time of every frame while you use the window. `--help` lists
every option and technique.

Which rendering techniques are being tested, and the results so far:
[docs/rendering-experiments.md](docs/rendering-experiments.md).

## Code

| File | Purpose |
|---|---|
| `src/main.rs` | Starts the program |
| `src/lib.rs` | The engine as a library, which the program and games use |
| `src/app.rs` | Window, input, main loop and command line |
| `src/editor.rs` | What the editor does: commands, undo, selecting and moving |
| `src/editor_ui.rs` | The editor's menus and panels |
| `src/editor_windows.rs` | The start screen, settings and questions |
| `src/widgets.rs` | The editor's colors, fonts and controls |
| `src/icons.rs` | The editor's icons |
| `src/preferences.rs` | What the editor remembers: recent scenes and settings |
| `src/document.rs` | A scene as it is edited and saved |
| `src/animation.rs` | Clips, keys, and the values between them |
| `src/timeline.rs` | The Animation tab: recording and editing keys |
| `src/camera.rs` | The camera: flying, and turning around a point |
| `src/mesh.rs` | Shapes, from cubes to trees |
| `src/model.rs` | Reading glTF models and their textures |
| `src/simulation.rs` | The ECS world, and the copy of it that is drawn |
| `src/frame_timer.rs` | The time of every single frame |
| `src/random.rs` | Repeatable random numbers |
| `src/sound.rs` | Playing sounds, louder the closer they are |
| `src/scene.rs` | What a scene is made of |
| `src/scenes.rs` | The demo and the test scenes |
| `src/scene_file.rs` | Finding, checking and loading scene files |
| `src/simulation.rs` | The world while it runs: an ECS, and the copy of it that is drawn |
| `src/scene_data.rs` | A scene's data on the graphics card |
| `src/gpu.rs` | Connecting to the graphics card and listing its features |
| `src/gfx.rs` | Short ways to create `wgpu` things |
| `src/settings.rs` | Which techniques are on |
| `src/path_settings.rs` | How a path-traced picture is made: samples, bounces and more |
| `src/renderer.rs` | Drawing the scene with `wgpu` |
| `src/visibility.rs` | Choosing what to draw, on the graphics card |
| `src/shadows.rs` | The sun's shadow, and drawing what casts one |
| `src/lamp_shadows.rs` | The shadows of lamps |
| `src/bounced_light.rs` | What every way to find bounced light has in common |
| `src/probes.rs` | Bounced light from probes |
| `src/screen_light.rs` | Bounced light from the picture itself |
| `src/tracing.rs`, `src/bvh.rs` | Following rays without ray tracing hardware |
| `src/upscaler.rs` | Drawing small and upscaling with MetalFX |
| `src/window_target.rs` | Showing the editor or a game in the window |
| `src/ui_painter.rs` | Drawing the editor's interface and the texts of games with `wgpu` |
| `src/bench.rs` | Benchmark |
| `src/long_run.rs` | Timing every frame of a long run, and pictures of a scene |
| `src/frame_timer.rs` | The times of every frame, without slowing it down |
| `src/profiler.rs` | Timing each pass on the graphics card |
| `src/reference.rs` | Path tracing, for the editor and for pictures to compare with |
| `src/denoiser.rs` | Hiding the noise of path tracing |
| `src/picture.rs` | Saving and comparing pictures |
| `src/shaders` | What runs on the graphics card |
| `scenes` | Scene files that come with Maximus |
| `src/game` | What games are written with: prefabs, events, states and files that reload |
| `macros` | `#[derive(Event)]` and `#[tuning]` |
| `examples` | Four small games, with their numbers and sounds |
| `docs/forest.py` | Building the forest in the picture above |
| `site` | The website |

## Contributing

How to build, test and release: [CONTRIBUTING.md](CONTRIBUTING.md).

## Next steps

- [ ] Bounced light and shadows for lamps in the presets, once they are measured
- [x] Loading 3D models with their textures
- [ ] Textures on the built-in shapes
- [x] Sound
- [ ] Physics
- [ ] A small trench level to walk through
