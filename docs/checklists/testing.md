# Testing before a merge

Every pull request is checked automatically: formatting, clippy, tests, a secret scan, a dependency
audit, builds for macOS and Windows, and a start of the engine on Linux, with the start screen, a
scene, the demo room, a scene with sound and two games. The rules of `examples/last_light` are proven with Kani. The Linux run uses a software graphics card and only
checks that the engine keeps running, not how it looks. When the website or a file it reads changes,
the website is built, tested and opened on a phone and a desktop screen too.

Some tests are left out of the automatic checks, because they draw. Run them yourself after a change to
the renderer: `cargo test -- --ignored`. They compare an edited scene with a newly opened one, an
animated scene with one that was built the way it looks at that time, path-traced pictures with
different settings, a scene in which objects come and go, buffers that grow with those of a new renderer,
and both kinds of bounced light with none. Others check the denoiser: that it comes closer to the
reference, doesn't jump when what moved stands still, shows surfaces from behind and ends at the exact
picture. They also work with a software graphics card.

Do these by hand:

1. Run `cargo run --release` and try what you changed.
2. Turn around the scene, fly with the right mouse button, press F5 and Shift F5, resize the window,
   minimize it and bring it back.
3. Switch to another app while flying and holding a key. The camera should stop, and the mouse
   should be free.
4. Choose every preset in the Render menu. The picture should change without a break. Then choose
   Path Traced: it should get clearer while nothing moves, and start again when something does.
   Preview an animation: it should look smooth, and Denoise in the Render tab should turn the
   noise back on. Stop the preview: it should not flicker or jump while the first samples come in.
   Raise the samples in the Render tab: it should go on from the picture that is there. Any other
   path tracing setting starts it again, except turning Denoise off.
   Press Play in either mode: the game should play in Realtime. Choose Path Traced
   while playing: the game should pause, and Play should go on in Realtime. Stop should bring back the
   mode from before. Try M in the full window.
   Also switch lamp shadows on and off in the Render tab, and change between both kinds of bounced light, in a scene
   with a moving lamp. The light should look the same while editing and playing. Drag an object around too. Light should not flicker, and no light should come through walls.
5. Add, move, rotate, scale and delete an object, with the mouse and with the keys. Undo and redo it
   all. Save the scene, open it again from the start screen, and quit with unsaved changes. Render
   choices should still be there after a restart.
6. Import a `.gltf` or `.glb` file with textures, from the File menu and by dropping it on the window.
   Look at it in Realtime and Path Traced. Save the scene, open it again and check that it is there,
   seen from the same place.
7. In the Animation tab, record an object at two times, drag a key, preview it, undo, play and stop.
   Save the scene and open it again.
8. With headphones, open `scenes/sound.json`, press Play and fly around the ball. The hum should repeat
   without a gap or clicks, get louder as you come near, and move from ear to ear as you turn. It should
   wait during Pause and end with Stop. Choose another sound for the ball, undo, and save.
9. After a change to `src/game`: play the four `examples`, listen to the shots in the shooter, and change `examples/assets/shooter.toml`
   while the shooter runs. Make a game with `cargo run -- new ../my_game` and start it.
10. If the picture changed, retake the pictures at 2560×1440 with
    `--bench --pictures-only --with none+sun+lights+sky,high,high+probes`, then
    scale them down:
    - `assets/screenshot.png`: the window of the editor with a scene and a selected object, 1440 pixels wide
    - `assets/examples`: frame 270 of `high+probes`, 480×300 with a palette of 128 colors and no
      transparency. `demo` isn't measured, so it is cut out of the editor's window while it plays
    - `docs/images/hero.jpg`: `outdoor`, frame 270, 1600 pixels wide
    - the other `docs/images`: frame 270 of `none+sun+lights+sky`, `high` and the reference, side by
      side, each 800 pixels wide
    - `docs/images/forest.jpg`: run `docs/forest.py`, then `--reference --open target/forest/forest.json`,
      1600 pixels wide
    - the website: [site/pictures.mjs](../../site/pictures.mjs)
