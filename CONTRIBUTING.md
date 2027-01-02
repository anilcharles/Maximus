# Contributing to Maximus

## Develop

You need [Rust](https://rustup.rs) and a C++ compiler, for the libraries that simplify meshes and read FBX files. On
macOS the C++ compiler comes with Xcode's command line tools, and on Windows with Visual Studio.
The tests of scripts, and scenes with scripts, also need `rustup target add wasm32-unknown-unknown`.
On Linux, building also needs `pkg-config`, `libasound2-dev` for sound and `libudev-dev` for game controllers (`alsa-lib-devel` and `systemd-devel` on Fedora), starting it needs `libasound2` and `libudev1`, and opening and saving
scenes, and choosing a folder for pictures, needs `zenity` or `xdg-desktop-portal`.

```sh
cargo run --release                          # start the engine
cargo test                                   # run the tests
cargo test -- --ignored                      # the tests that need a graphics card
cargo clippy --all-targets -- -D warnings    # find common mistakes
cargo fmt                                    # format the code
```

Path-traced pictures that stand still are cleaned up by [Open Image Denoise](https://www.openimagedenoise.org), which is too
large for this repository. `./get-denoiser.sh` puts it into `target/oidn`, on Windows from Git Bash.
It has files for Macs with Apple silicon, and for Windows and Linux with 64-bit Intel or AMD processors.
Everything else works without it.

The processor can follow light in Path Traced instead of the graphics card. `./get-cpu-renderer.sh` puts what that needs into
`target/cpu-renderer`: [lavapipe](https://docs.mesa3d.org/drivers/llvmpipe.html) for a Mac, and Microsoft's shader compiler for Windows.
On Windows, graphics cards without Vulkan need it too, for bounced light and Path Traced.
On Linux, lavapipe is often in the package `mesa-vulkan-drivers`. `--reference --device cpu` draws with it too.

Binaural sound and sounds that come back from walls need [Steam Audio](https://valvesoftware.github.io/steam-audio).
`./get-steam-audio.sh` puts it into `target/steam-audio`. Without it, sounds come from their side.

NVIDIA DLSS can do the upscaling on a GeForce RTX graphics card, and show made-up frames between those that are drawn.
Its files are not open source, so they are neither in this repository nor in a release, and a build has it only when asked.
It needs Linux or Windows, and libclang (`libclang-dev`, or LLVM on Windows). By using it, you agree to
[NVIDIA's license](https://github.com/NVIDIA/DLSS/blob/main/LICENSE.txt). Never pass on a build that contains it, before
what [Upscaling](docs/rendering-experiments.md#nvidia-dlss) lists is done.

```sh
./get-dlss.sh                                # puts DLSS into target/dlss
cargo run --release --features dlss
```

Last Light is a small maze game. Its stones and figures are made by a script, and it downloads the
surfaces, rocks, fire pits, a barrel and a crate from [Poly Haven](https://polyhaven.com). The script needs Pillow. If Python can't check the
certificate of the download on a Mac, set `SSL_CERT_FILE=/etc/ssl/cert.pem`.

```sh
python3 docs/last_light_game.py
cargo run --release -- --last-light          # W A S D or arrows to walk, Space throws a flare
                                             # Enter plays again, Esc quits
```

The templates of the New Project window are in `assets/templates`. Python scripts make them: change the code in
`docs/templates/scripts` or the scenes in `docs/templates/scenes.py`, not the files they write. The pictures are path traced,
which takes some minutes. `docs/templates/models.py` makes the models, and says what it needs at its top.

```sh
python3 docs/templates/scenes.py             # puts the code and the scenes into assets/templates
cargo build --release
python3 docs/templates/pictures.py           # needs pip install bpy
```

`src/script_api.rs`, `src/player_script.rs` and the code of the templates are no part of the engine, so `cargo fmt` skips them:
`rustfmt --edition 2024 src/script_api.rs src/player_script.rs docs/templates/scripts/*/*.rs`.

On Windows, a command line doesn't wait for a release build, because that opens no black window. To read what
`--bench` and the like say, use `cargo run --release -- --bench`, or `start /wait maximus --bench`.

A double click on a project, a file that ends in `.maximus`, opens Maximus. On a Mac, that needs an app, which `.github/mac_app.sh` makes.
On Windows and Linux, a release tells the system when it starts. For a build of your own, run `cargo run --release -- --register` once.

To see which graphics card is used, start it with `RUST_LOG=maximus=info`.

## Code

| File | Purpose |
|---|---|
| `src/main.rs` | Window, input and main loop |
| `src/editor.rs` | What the editor does: commands, undo, selecting and moving |
| `src/editor_ui.rs` | The editor's menus and panels |
| `src/technique_ui.rs`, `src/find_ui.rs` | The Render tab, and the window that finds anything |
| `src/editor_windows.rs` | The start screen, settings and questions |
| `src/new_project.rs` | Asking what a new project starts from, for its name and where it is stored |
| `src/export.rs`, `src/export_ui.rs` | Making a game of its own from a project, which needs no Maximus, and its window |
| `src/screens.rs` | Menus and health bars over a game: what a screen is made of, and where each part lies |
| `src/screen_play.rs` | Showing them in a game: which are open, and what the mouse, the keys and a controller do |
| `src/screen_ui.rs`, `src/screen_canvas.rs` | Making them in a tab: the tree of parts and the details, and the picture in the middle |
| `src/screen_tools.rs` | What AI tools can do with them |
| `src/controllers.rs` | Game controllers: what is held on those that are connected |
| `src/saves.rs` | Games that scripts save, and values that they keep for good |
| `src/packed.rs` | The encrypted file of an exported game, with its scenes, code and assets. Whatever a scene reads from a file has to be read through it |
| `src/player.rs` | Playing such a game: it is the same program, with a folder `GameFiles` next to it |
| `src/project_file.rs` | The files of projects, and letting the system open them with Maximus on a double click |
| `src/templates.rs` | What a new project can start from, and writing its files |
| `src/file_window.rs` | Asking for a file while the editor goes on drawing |
| `src/widgets.rs` | The editor's colors, fonts and controls |
| `src/windows_start.rs`, `build.rs` | What only Windows needs: text for who starts it from a command line, the size of the window, and the program's icon |
| `src/app_icon.rs` | The icon of Maximus in the Dock or the taskbar |
| `src/icons.rs` | The editor's icons |
| `src/preferences.rs` | What the editor remembers: recent projects and settings |
| `src/recovery.rs` | Copies of unsaved work, for after a crash |
| `src/update.rs` | Finding, downloading and checking a new version |
| `src/install.rs` | Putting it in place, and the one before back if it doesn't start |
| `src/update_ui.rs` | How updates look |
| `src/document.rs` | A scene as it is edited and saved |
| `src/scene_tabs.rs` | The scenes of a project and their tabs |
| `src/materials.rs` | Materials and images that objects share |
| `src/file_assets.rs` | The 3D models and HDRIs in the assets, and the rule that a scene uses no others |
| `src/file_ui.rs` | How they look in the assets and the inspector |
| `src/model_picture.rs` | The pictures of models in the assets, drawn by the processor |
| `src/folders.rs` | Folders that sort the hierarchy and the assets |
| `src/folder_ui.rs` | How they look |
| `src/material_graph.rs` | The nodes of a material, and turning them into shader code |
| `src/material_functions.rs` | Material functions and named reroutes: graphs that are put into others |
| `src/graph_layout.rs` | Aligning nodes, and which ones have to do with each other |
| `src/material_values.rs` | What the nodes give at a point, worked out by the processor. The formulas have to match those in the shader |
| `src/displacement.rs` | Displacement: moving the surface of a mesh by its material |
| `src/material_editor.rs` | What the Material Editor does: every change to materials and images |
| `src/material_ui.rs` | The panels of the Material Editor, and materials in the inspector and assets |
| `src/graph_ui.rs` | The nodes in the Material Editor |
| `src/graph_canvas.rs` | What every panel with nodes needs: where it looks, the background, wires and comments |
| `src/material_preview.rs` | The pictures of materials on a ball, a cube or a plane |
| `src/material_tools.rs` | What AI tools can do with materials |
| `src/procedural.rs` | Procedural generation: rules that place things on surfaces |
| `src/procedural_ui.rs` | How it looks in the inspector |
| `src/procedural_tools.rs` | What AI tools can do with it |
| `src/terrain.rs` | Terrain: hills carved by water, and their material |
| `src/fluids.rs` | Smoke and fire as air that flows in a grid |
| `src/weather.rs` | What rain and snow leave on surfaces: water, puddles and snow |
| `src/sculpt.rs` | Brushes that shape terrain, and how what was shaped is saved |
| `src/sculpt_ui.rs` | Shaping terrain with the mouse, and its rows in the inspector |
| `src/volumes.rs` | Post process volumes: places with their own fog, exposure, look and echo |
| `src/scenery_ui.rs` | How both look in the inspector |
| `src/scenery_tools.rs` | What AI tools can do with them |
| `src/sounds.rs` | Sounds as they are saved, how they get quieter with the distance, and the echo of places |
| `src/hearing.rs` | What is heard while a scene plays or the viewport shows how things move: distance, walls, echo, and what scripts say |
| `src/moments.rs` | Sounds that start at a moment: those on the timeline, and the steps of characters |
| `src/tracks.rs` | What feet, balls and crates leave in soft ground |
| `src/sound_files.rs` | Reading sounds piece by piece |
| `src/speakers.rs` | Giving sounds to the sound device, with Kira |
| `src/space.rs` | How a sound reaches each ear and comes back from walls, on the thread of the sound device |
| `src/sound_walls.rs` | Following sounds from wall to wall, on a thread of its own |
| `src/surfaces.rs` | What surfaces do to sounds |
| `src/steam_audio.rs` | The functions of Steam Audio that are used |
| `src/mixer.rs` | The Mixer as it is saved: groups of sounds with a volume, a limit and effects |
| `src/bus.rs` | What a group does to its sounds, on the thread of the sound device |
| `src/mixer_ui.rs` | The Mixer below the viewport, the list of what is heard, and a group in the inspector |
| `src/mixer_tools.rs` | What AI tools can do with the Mixer |
| `src/sound_editor.rs` | What the editor does with sounds: importing them and giving them to objects, and the icons of sounds and hidden lamps |
| `src/sound_ui.rs` | How they look in the assets, the inspector and the scene, and where selected lamps shine |
| `src/sound_tools.rs` | What AI tools can do with them |
| `src/cues.rs` | Sound Cues as they are saved: nodes that say which sounds play, and how |
| `src/cue_player.rs` | What a cue plays at each moment |
| `src/cue_editor.rs` | What the editor does with cues: their tabs, selecting, copying and listening |
| `src/cue_graph.rs` | The nodes and wires of a cue, and dragging them |
| `src/cue_ui.rs` | What is around them: the preview, the details and the list of nodes |
| `src/synth.rs` | The nodes of synths, which are kept and edited as cues are |
| `src/synth_player.rs` | Computing a synth, on the thread of the sound device |
| `src/synth_ui.rs` | What only synths have in their tab: pictures of what is heard, and their details |
| `src/music.rs` | Music as it is saved: sections, layers, loops and short hits |
| `src/music_player.rs` | Playing music on the beat, on the thread of the sound device |
| `src/music_ui.rs` | The tab of music |
| `src/made.rs` | What synths and music have in common while they play: volume, pitch, pauses and changes |
| `src/made_tools.rs` | What AI tools can do with synths and music |
| `src/figures.rs` | What the ready-made objects of a game look like |
| `src/reusable.rs`, `src/reusable_ui.rs`, `src/reusable_tools.rs` | Objects that are saved once and used in every scene, in the editor and for AI tools |
| `src/shared.rs` | What all scenes of a project have together: code, sounds, the Mixer, screens, reusable objects, and their materials and models |
| `src/scripts.rs` | Scripts: compiling them with the person's own Rust, and what is known about them |
| `src/script_api.rs` | What scripts can use. It is compiled with them, not with the engine |
| `src/player_script.rs` | The code of the ready-made player. Also compiled with the scripts |
| `src/player_script_old.rs`, `src/player_script_health.rs`, `src/player_script_keys.rs`, `src/player_script_controllers.rs` | Earlier versions of the player, to find it in older scenes |
| `src/game.rs` | Running the compiled scripts while a scene plays |
| `src/code_editor.rs` | What the editor does with scripts, and how it plays them |
| `src/code_ui.rs` | How they look: the code tab, scripts in the inspector and files in the assets |
| `src/script_tools.rs` | What AI tools can do with code |
| `src/physics.rs` | Objects that fall and collide while a scene plays |
| `src/destruction.rs` | Buildings and things that break while a scene plays: pieces, what falls, explosions and dust |
| `src/fracture.rs` | Cutting an object into the pieces it can break into, and what concrete, brick or glass can take |
| `src/loads.rs` | How much weight every joint between pieces carries, which decides if a damaged building stands |
| `src/breaking_sounds.rs` | What breaking, falling and explosions sound like, computed without files |
| `src/breaking_ui.rs`, `src/breaking_tools.rs` | How breaking looks in the inspector, and what AI tools can do with it |
| `src/routes.rs` | Ways around walls for enemies and everyone else who walks |
| `src/animation.rs` | Clips, keys, and the values between them |
| `src/skeleton.rs` | Bones, their animations, and fading, mixing and layering those |
| `src/characters.rs` | What objects with a skeleton play, in the editor and in a game |
| `src/crowds.rs` | Which characters of a large crowd share copies of their meshes |
| `src/character_ui.rs` | How they look in the inspector |
| `src/limbs.rs` | Legs that stand on slopes and steps, and which limbs a body falls with, found by the names and sizes of bones |
| `src/ragdoll.rs` | How a body falls and comes to rest, with the joints between its limbs |
| `src/attached.rs` | What goes along with a bone of a character, such as a sword in its hand |
| `src/character_tools.rs` | What AI tools can do with them |
| `src/cloth.rs` | Cloaks, skirts and hair that swing as a character moves and in the wind |
| `src/skinning.rs` | Bending their meshes on the graphics card |
| `src/faces.rs` | Shapes of faces (morph targets), blinking, and mouths that follow a voice |
| `src/mcp.rs` | The server that AI tools connect to |
| `src/agents.rs`, `src/agents_ui.rs` | AI agents that run in the editor: starting them, and their panel |
| `src/terminal.rs`, `src/terminal_ui.rs` | The terminal they run in, and how it looks |
| `src/tools.rs` | What AI tools can do in the editor |
| `src/mesh_tools.rs` | How AI tools model |
| `src/look_tools.rs` | What they find out without a picture: what is at a point, how things move, how sounds are and what drawing costs |
| `src/timeline.rs` | The Animation tab: recording and editing keys |
| `src/camera.rs` | The camera: flying, and turning around a point |
| `src/walk.rs` | W A S D and the mouse wheel: moving the view smoothly |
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
| `src/model/fbx.rs` | Reading FBX models |
| `src/model/bones.rs` | Finding the skeletons and animations in those files |
| `src/read_files.rs` | Models, images and HDRIs that stay in memory for when a scene opens again |
| `src/texture_cache.rs` | Compressed textures from earlier starts |
| `src/random.rs` | Repeatable random numbers |
| `src/scene.rs` | What a scene is made of |
| `src/scenes.rs` | The demo and the test scenes |
| `src/demos.rs`, `src/demo_ui.rs` | The V8 demo, which is downloaded the first time |
| `src/daylight.rs` | Where the sun is at a place, on a date and at a time |
| `src/measure.rs` | The tool that measures between two points |
| `src/sky.rs` | The sun and the sky, and reading HDRI pictures |
| `src/sky_ui.rs` | How they look in the editor |
| `src/scene_data.rs` | A scene's data on the graphics card |
| `src/gpu.rs` | Connecting to the graphics card and listing its features |
| `src/gfx.rs` | Short ways to create `wgpu` things |
| `src/settings.rs` | Which techniques are on |
| `src/setting_costs.rs` | How many milliseconds each technique adds to a frame of the open scene, by switching one after the other |
| `src/idle.rs` | Which techniques can't change the picture of a scene, and why |
| `src/path_settings.rs` | How a path-traced picture is made: samples, bounces and more |
| `src/path_methods.rs` | What each method of path tracing remembers. Their shaders are in `src/shaders/path_methods/` |
| `src/renderer.rs` | Drawing the scene with `wgpu` |
| `src/visibility.rs` | Choosing what to draw, on the graphics card. The processor only leaves out what can't be seen for sure |
| `src/virtual_textures.rs` | Keeping only the parts of images that can be seen on the graphics card: [how it works](docs/virtual-texturing.md) |
| `src/virtualized_geometry.rs` | Drawing clusters only as detailed as can be seen: [how it works](docs/virtualized-geometry.md) |
| `src/impostors.rs` | Drawing small, distant objects as flat pictures |
| `src/voxels.rs` | Drawing distant leaves as voxels the size of a pixel, and simple leaves for light rays |
| `src/virtual_shadows.rs` | The sun's shadow in pages, sharp at any distance |
| `src/occlusion.rs` | The depth in small sizes, to find what is hidden |
| `src/air.rs` | Fog that light shines through, and clouds |
| `src/decals.rs` | Pictures on the surfaces of other objects |
| `src/exposure.rs` | Automatic exposure |
| `src/lens.rs` | Depth of field and motion blur |
| `src/subsurface.rs` | Light that gets into skin and wax |
| `src/particles.rs` | Smoke, fire, sparks, dust, rain and snow, in Realtime and in Path Traced |
| `src/particle_settings.rs`, `src/particle_ui.rs`, `src/particle_tools.rs` | What can be set for them, in the inspector and by AI tools |
| `src/water.rs` | Water with waves |
| `src/glass.rs` | See-through objects, which bend what is behind them |
| `src/instancing.rs` | Finding the twigs that a tree repeats, to keep them once |
| `src/streaming.rs` | The meshes in graphics memory, and which of them are detailed |
| `src/shadows.rs` | The sun's shadow |
| `src/film.rs` | The film look: glow around bright things |
| `src/reflections.rs` | Mirroring what else is in the picture, and with rays what is not |
| `src/many_lights.rs` | Many Lights: shadows for every lamp, with rays |
| `src/upscaler.rs` | Drawing small and upscaling, with MetalFX or `shaders/upscale.wgsl` |
| `src/dlss.rs`, `src/dlss/ngx.rs` | NVIDIA DLSS: its modes, upscaling and made-up frames. Only with `--features dlss` |
| `src/window_target.rs` | Showing the editor and the scene in the window, and drawing previews and pictures |
| `src/ui_painter.rs` | Drawing the editor's interface with `wgpu` |
| `src/last_light.rs` | Playing Last Light: walking, embers, shades and the camera behind the traveller |
| `src/last_light/rules.rs` | Its rules, which Kani can prove |
| `src/bench.rs` | Benchmark |
| `src/profiler.rs` | Timing each pass on the graphics card |
| `src/memory.rs` | How much memory Maximus uses, and the computer has |
| `src/processor_time.rs` | How long the processor works on a frame, without waiting |
| `src/reference.rs` | Path tracing, for the editor and for pictures to compare with |
| `src/denoiser.rs` | Hiding the noise of path tracing while playing |
| `src/still_denoiser.rs` | Cleaning up path-traced pictures that stand still with Open Image Denoise |
| `src/picture.rs` | Saving and comparing pictures |
| `get-denoiser.sh`, `get-cpu-renderer.sh`, `get-steam-audio.sh`, `get-dlss.sh` | Downloading Open Image Denoise, what the processor needs to follow light, Steam Audio, and NVIDIA DLSS |
| `src/processor.rs` | Opening the processor as if it were a graphics card |
| `src/processor_tracer.rs` | Path tracing on the processor, in a thread of its own |
| `src/shaders` | What runs on the graphics card |
| `docs/forest.py` | Building the forest in the picture at the top |
| `docs/glossy-light.py` | Making the tables for what surfaces mirror of rectangular lamps |
| `docs/denoise.py` | Cleaning a path-traced picture that was saved with few samples |
| `docs/wood.py` | Building the fir wood on the website's page about procedural generation |
| `docs/yard.py`, `docs/harbor.py` | Building the brick yard and the harbor on the website's pages about features |
| `docs/materials.py` | Building the balls on the website's page about materials |
| `docs/coins.json` | A small game with scripts: a player, coins and a door |
| `docs/arena.json` | A small game with enemies that come in waves, and rules that count points |
| `docs/every-setting.json` | A scene in which every technique but Hierarchical Instancing has something to do, to measure them with `--bench --scene docs/every-setting.json` |
| `docs/demolition.py`, `docs/demolition.json` | Building a street of houses that can be shot to pieces, and that scene |
| `docs/outposts.py`, `docs/outposts.json` | Building a game of six levels and an ending, and that game |
| `docs/valley.py` | Building a valley with a river, a wood and mountains |
| `docs/city` | Building the sci-fi city, with its towers, trees and people. How is in `compose.py` |
| `docs/last_light_game.py` | Building the maze that Last Light is played in |
| `site` | The website |

## The website

The website is in `site`, made with [Astro](https://astro.build). You need Node.js 22.

```sh
cd site
npm ci
npm run dev                                  # http://localhost:4321/Maximus/
npm test                                     # links, and that it matches the engine
```

Go through the [website checklist](site/CHECKLIST.md) before calling a change to it done.
[pages.yml](.github/workflows/pages.yml) publishes it from `main`. That needs one setting, once:
**Settings → Pages → Source: GitHub Actions**.

## Making a change

1. Make a branch from `main` and open a pull request to `main`. Name the branch by what it is for,
   then a few words in lowercase with hyphens, such as `feature/scene-tabs`:
   - `feature/` for something new
   - `bugfix/` for a fix
   - `docs/`, `chore/`, `ci/`, `test/` or `refactor/` where neither fits
2. Give the pull request a title in this form. It becomes the commit message, and decides the
   next version:
   - `fix: …` for a bug fix (0.1.0 → 0.1.1)
   - `feat: …` for a new feature (0.1.0 → 0.2.0)
   - `feat!: …` for a change that breaks existing use (before 1.0: 0.1.0 → 0.2.0)
   - `docs: …`, `ci: …`, `test: …`, `refactor: …` or `chore: …` for the rest; these release nothing
3. Wait for the checks to pass, then squash and merge. Delete the branch after the merge.

## Checklists

- [Testing before a merge](docs/checklists/testing.md)
- [Reviewing a change](docs/checklists/reviewing-a-change.md)
- [Changing the website](site/CHECKLIST.md)

## Releases

[release-please](https://github.com/googleapis/release-please) reads the commit messages on
`main` and keeps one release pull request open, with the next version and its changelog. Merging
it creates the release, and [release.yml](.github/workflows/release.yml) attaches the engine for
macOS (Apple silicon), Windows and Linux. Then it builds the website again, whose Download page
offers these files.

release-please needs one setting, once: **Settings → Actions → General → Allow GitHub Actions to
create and approve pull requests**.

### Updates

After the builds, a release attaches `maximus-update.txt`: the version, what is new, and the size and
hash of each download, signed. Installed copies read it from the newest release, and only accept it with
a signature from a key in [assets/update-key.pub](assets/update-key.pub), which is built into them. To
set this up, once, before the first release that should be able to update itself:

```sh
ssh-keygen -t ed25519 -N "" -C "Maximus updates" -f maximus-update-key
gh secret set UPDATE_SIGNING_KEY < maximus-update-key
mv maximus-update-key.pub assets/update-key.pub    # commit this one
```

Then keep `maximus-update-key` somewhere safe outside the repository, such as a password manager, and
delete the file. Who has it can send a program to everyone who uses Maximus, and without it,
installed copies can't be updated any more. Without the secret, a release has no list and isn't offered.

To change the key, add the new one on a second line of `assets/update-key.pub` and release that with the
old key. Later releases can use the new one. Copies that never got that release in between have to be
downloaded again by hand.

When the format of saved scenes changes in a way that older versions can't read, raise `VERSION` in
[src/document.rs](src/document.rs). The update window then says so, and originals are kept.

The Mac app isn't notarized by Apple, which needs a paid developer account. So macOS blocks it the
first time, until **System Settings > Privacy & Security > Open Anyway**. The program for Windows isn't signed
either, so Windows may warn about it, until **More info > Run anyway**.

### Checks on the release pull request

GitHub does not start the checks on a pull request that release-please opens. To run them, close
that pull request and open it again.
