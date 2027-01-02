# Testing before a merge

Every pull request is checked automatically: formatting, clippy, tests, a secret scan, a dependency
audit, builds for macOS and Windows with a test that replaces a program there, all tests that don't draw on Windows too, and a start of the engine on Linux and on Windows, with the start screen and with a scene. These starts use a
software graphics card and only check that the engine keeps running, not how it looks. When the
website or a file it reads changes, the website is built, tested and opened on a phone and a desktop
screen too. The denoiser for pictures that stand still cleans up a small pattern on Linux and Windows, without a
graphics card. The processor also path traces a small picture on Windows, with a program that comes
with Windows and stands in for a graphics card.

What is heard is checked without speakers, in the numbers that a sound device would get.

Some tests are left out of the automatic checks, because they draw. Run them yourself after a change to
the renderer: `cargo test -- --ignored`. They compare an edited scene with a newly opened one, an
animated scene with one that was built the way it looks at that time, the nodes of materials with what the processor gets for them, a material made of nodes with a plain
one that has the same values, a ball of each Shading Model and of glass in realtime with the path-traced one, and path-traced pictures with
different settings, and check that every method of path tracing shows the same light, can be played and forgets the sun when it is off, that an HDRI lights like a sky that looks the same, that materials that glow light a path-traced scene, lamps cast shadows (with maps and with rays), also large ones and a thousand that overlap, spot and rectangular lamps look like in Path Traced, mirrors show
what the path tracer shows and bounced light follows edits, also with demand-driven light probes. One checks that shadows are not black, where light probes still wait for their turn, and that a closed room is dark from the start and soon after a camera got there from elsewhere. Two check that light bounces 100 m from the camera, and that simple leaves
give nearly the same light as the real ones, also after edits and after the preview of a camera was drawn. One draws textures
with and without block compression. Others check the denoiser:
that it comes closer to the reference, doesn't jump when the game is paused, shows surfaces from behind and
ends at the exact picture, and that its blotches stay calm while a scene plays. One checks that the processor draws the same as the graphics card, if it can: see [Path tracing on the processor](../rendering-experiments.md#path-tracing-on-the-processor). The one for pictures that stand still is only checked after `./get-denoiser.sh`. One
checks that simpler meshes cast no shadows on themselves. One checks that virtualized geometry draws
the same picture, one that its tiny triangles look the same from a compute shader (it checks nothing on graphics cards without 64-bit atomics, such as an M1), two do that for virtual texturing (`virtual_texturing_draws_the_same_with_fewer_pixels` failed on an M1 Max on 2027-01-01), one checks that the house of the Architecture template has warm colors, one that grounds keep their red however many images their materials have, one that streamed meshes look like whole ones, one that a stroke on a terrain looks like a new scene, one that smoke and fire flow as volumes, one that trees drawn from copies of their twigs do, one that a lens blurs what is out of focus, one that a shutter blurs what moves, one that contact shadows are like path-traced ones, one that a look only changes the picture when it is on, one that techniques without work are left out, one that automatic exposure gets used to the light, one that far shadows that take turns look the same, one that decals are put on surfaces, one that light gets into skin and through leaves, one that characters and their faces bend as the processor works it out, one that rays hit the last shape of those that take turns, one that only draws of nothing are left out, one that a cloak swings, one that smoke, fire, dust and sparks are seen and hidden behind walls, one that particles stop at what is in their way, one that they look the same however a time is reached, one that the denoiser keeps them, one that water mirrors and shows what is below, one that see-through things under it look like solid ones, one that rough glass shows what is far away, one that glass can be path traced after virtual texturing was on, one that plants and their shadows sway in the wind, one that light shines through fog and clouds, one that a volume does what the World tab does, one that a terrain looks the same path traced, one that path tracing is as sharp kilometers away from the middle of the world, one that low light shows no triangles on round surfaces when path traced, one that objects hidden behind others are skipped and none is missed, one that virtual shadows reach far away and follow edits, one that voxels look like the leaves they stand for, one that impostors look like the meshes, one that they lean with the wind and one that they follow edits. One checks that the pictures of materials
keep what they show while a material's new shaders are compiled. They also
work with a software graphics card, though not all of them with the one of Windows: it is slow, and on 2027-01-01 it
failed `virtual_texturing_draws_the_same_with_fewer_pixels`, `virtual_shadows_are_sharp_far_away`,
`exposure_gets_used_to_the_light`, `rays_to_lamps_follow_edits` and `an_edited_scene_looks_like_a_new_one`.

Three more check upscaling: that it comes closer to a picture with 16 times as many pixels, that it keeps a
detailed sky sharp, and that finer images of materials make it sharper, as DLSS gets them. On a GeForce RTX graphics card, they check NVIDIA DLSS too, and one more that
made-up frames lie between those that were drawn: `./get-dlss.sh`, then `cargo test --features dlss -- --ignored upscaling made_up_pictures`.
One checks that upright lines stay upright in a camera that looks up, and one that a 360° picture shows every side.

Do these by hand:

1. Run `cargo run --release` and try what you changed. Maximus should have its own icon in the Dock or the taskbar.
   On Windows, no black window opens with a release build, the title bar is dark, a small screen is filled, `maximus --version` can be
   read in a command line, and an option that doesn't exist opens a window that says so when a shortcut has it.
2. Turn around the scene, move with W A S D with and without the right mouse button, scroll with a mouse
   wheel (the view glides, without steps, and always gets further forward), tap W for the Move tool (also while editing a mesh),
   turn the wheel while flying (the speed changes, and stays after a restart), change both speeds with the
   button above the viewport, also while W is held, press F5 and Shift F5, resize the window and maximize it, also in a
   scene that is slow to draw (there the picture is stretched while the size changes, and sharp soon after; elsewhere it follows at once),
   minimize it and bring it back.
   In a program with DLSS on an RTX 40 or 50, also choose 2x to 6x for Frame Generation while the frame rate is shown: it should say how many
   are drawn, and with VSync on a 60 Hz screen the menu should say that it is 2x.
   Select an object far away in the Outliner and press F: nothing of the old view should be left behind.
3. Switch to another app while flying and holding a key. The camera should stop, and the mouse
   should be free.
4. Choose every preset in the Render menu. The picture should change without a break. In the Render tab, techniques show how many
   milliseconds they take, and **0 ms, no effect** if the scene has nothing for them, such as Film Look in a new scene. **Measure Every Setting**
   takes about half a minute, and then every technique that does something in the scene has its milliseconds, red if it adds them and green if it saves them. All settings are as before. The button
   is there in Path Traced and Static too, and changes to Realtime. Then choose
   Path Traced: it should get clearer while nothing moves, and start again when something does.
   Play a scene that moves: it should look smooth, and Denoise in the Render tab should turn the
   noise back on. Pause: it should not flicker or jump while the first samples come in.
   Raise the samples in the Render tab: it should go on from the picture that is there. Any other
   path tracing setting starts it again, except those in Denoising. Of those, only turning Denoise on, and choosing Guides for the first time, may do it. After `./get-denoiser.sh`, the
   picture should get clean at 4 samples while nothing plays, and turning both off should show the exact one at once.
   With Start at 200 and Denoise off, it should stay noisy until then. Changing Quality, Guides, Prefilter, Strength or
   Use GPU should change the picture soon, without starting it again.
   Choose each Method in the Render tab: the text below it should explain it, and How it works should open its
   part of the website. Do it also in a scene with an HDRI: the picture should start again and end up with
   the same light. Fly around and play with each: no trails or blocks of light should stay behind.
   With Light Cache, pause a game for some seconds and play on, and switch the sun off: its light should go away soon.
   Choose each Device in the Render tab, and a picture from the Render Queue with each: the names should be right, the picture
   the same, and the window should go on drawing while the processor works. Turn around, play, and change the scene with
   CPU, and quit while it works.
   What Path Traced doesn't use should be gray in the Render tab, the toolbar, the Render menu and the settings.
   Choose Static while playing: the game should pause, look like Realtime, and fall to about 1 fps after a few
   seconds, also in the full window (View > Frame Rate). Moving the mouse should leave it at 1 fps, and buttons should still light up under it. Turn the camera and move an object: the picture should follow at once. Play should go on in the mode from before. Try M in the full window.
   In Path Traced, the samples should be at the top left instead of the frame rate, with and without View > Frame Rate.
   In Realtime, the time after GPU should change with the preset. The time after CPU should stay about the same then, far below GPU in a simple scene with a high preset, and grow while many characters move. Memory should be about what Activity Monitor says, or a little more than the Task Manager does, and grow with a larger scene. Turn off Render > VSync: a fast graphics card should draw more frames than the screen can show, also after a restart.
   On a screen with HDR (a MacBook Pro, or Windows with HDR on), turn on Render > HDR in a scene with lamps: they should get brighter than
   the white of the interface, whose colors stay as they are, also while the brightness of the screen changes, after the window moves to
   another screen and after a restart. On Path Traced it should be the same, also when it is turned on after
   the picture has all of its samples. HDR Highlights should change how bright lamps get. A screenshot should look as without HDR. On other screens the
   menu says "Not on this screen".
5. Choose New Project on the start screen, go through the templates with the arrow keys while the name is selected, then name it and choose its folder with Choose.
   Make one from each template: it should look like its picture, have its files in a folder beside it, and play. Shoot a barrel, load the
   pistol and go through the store's door in First Person Game, ride the platform and get the key card in Third Person Game, and walk
   through the house with the lamps off (L). A name that is taken can't be
   created, and Esc changes nothing. Create another one while the open project has unsaved changes, and cancel that
   question once: the name should still be there. After a restart, the last folder is offered again.
   Add, move, rotate, scale and delete an object, with the mouse and with the keys. Then do the same
   with several, selected with Shift and a click or a box. Undo and redo it all. Save the scene:
   it keeps drawing behind the file window. Then open it again from the start screen, and quit with unsaved changes. Render choices should still
   be there after a restart.
   Close Maximus and double click the project's file: Maximus opens with it. Change something and double click another
   project: on a Mac, the open Maximus asks about the changes first, and elsewhere a second one opens. Open a project that ends in `.json` and save it: it keeps that ending.
   Double click the scene's tab and type another name, undo it, then add two scenes with + beside the tabs, change each,
   and go from one to the other: each is as you left it, also its camera and what can be undone. Open a material in one.
   With large models and images in one of them, going back to it takes well under a second. Export a model again
   while another scene is open: it is new when you go back.
   Code and reusable objects are in all of them, and still there after one is deleted.
   Save an imported model as a reusable object: the other scene has its model in Assets, and can place it.
   Duplicate and delete one with a right click. Save, open the project again and check that all are there.
6. Press Tab on a cube. Extrude, inset, bevel and cut it, with the keys and with the bar above the
   viewport, change the last step in the inspector, and undo it all. Do some of it while path tracing.
7. Import a `.gltf`, `.glb` or `.fbx` file with textures, from the File menu and by dropping it on the window.
   Choose several at once, and one among them that is broken: the others are there, one message names the broken one, and one Undo takes them all back.
   What has an emissive color in a glTF file, and no images, glows.
   Both only put it into Models in Assets, with a picture. Drag it into the scene, double click it, and place it from its menu. Rename it,
   and try to delete it while something uses it: that is refused. Open a scene from an older version: its models and its HDRI are in Assets.
   Look at it in Realtime and Path Traced. Save the scene, open it again and check that it is there,
   seen from the same place.
   Set the Sky's Source to Physical and move the Sun from 90 to -10 degrees: the light should change
   smoothly, to orange and then dark. Choose Color: the colors from before should be back. Import a `.hdr` file
   and drag it from Assets into the scene, turn it, and press Match to HDRI on the Sun. Hide the Sun: its light should go.
   Show it again, set Set By to Place and Time, and choose Physical for the sky. Drag Time: the sun rises in the east and sets when
   the text below says. Choose Sydney, then Other, change the latitude, and turn North. Turn the sun with its handle: the text says so, and
   the button puts it back. Undo it all.
8. Right click in Assets and choose New Material: it should be there, without a tab. Then choose Material >
   New Material on a cube, and press Edit in the inspector to open its tab. Drop an image file on the window, connect it to Base Color and
   apply it. In a node, drag a number, type one and pick a color, and undo each. Drag the red, green and blue bars
   of a Color. Double click a node's heading and give it another name, write a note for it, and double click a wire.
   Add a Blend between two colors, choose other Modes and look at its heading. Connect Voronoi to Normal From Height and that to
   Normal: the ball should have bumps, also when path traced. Connect Per Instance Random to a Hue Shift on several objects.
   Select three connected nodes, right click one and choose Collapse to Function: the ball should look the same. Change the function in its own
   tab and apply it: the material changes too. Use it in a second material from the add menu, Expand it there, and undo. Drag it there from Assets too. Choose New Material Function in the Material menu, and give its parameters a Sort Priority.
   Delete a function that is used: it should say why not. Change a parameter in a function with a Material Instance, and save and open the scene again. Make a Named Reroute, use
   its name elsewhere and rename it. Align several nodes with a right click and with Shift+A, press Q to straighten a wire, and try both entries of View.
   Choose each Shading Model and look at it in Realtime and Path Traced: the inputs it doesn't use are dimmed. Connect
   Noise to Ambient Occlusion: only light from all around gets darker.
   Connect an image of heights or Noise to Displacement, change its Magnitude, Center and Triangles, and apply it: the outline and the
   shadow should have the bumps too, also in an imported model without animations. Look at it in Realtime and Path Traced. Create an instance, change a number, an image and a switch in the
   inspector and drag the instance onto another object. Rename the parameter in the material and apply: the instance keeps its value. Undo it all. Set Masked and an opacity mask: the
   shadow should have the holes too. Set Translucent with a Refraction of 1.5, then a higher Roughness, then Additive, then Two Sided: look at each in
   the preview, in Realtime and in Path Traced, also in front of the sky, half in Water, and with Volumetrics on. Save the scene, open it again, and close a tab without applying.
9. Right click in the Hierarchy and in Assets and choose New Folder. Name them, drag objects and a
   material into them and out, delete the folders, undo, then save and open the scene again.
10. In the Animation tab, record an object at two times, drag a key, preview it, undo, play and stop.
   Save the scene and open it again.
11. Add Procedural Generation above a ground that isn't level. Move and scale its box, press Next beside the
   seed, choose the ground as its surface, add a thing from the scene to a layer, and change each number
   once. Click one of its trees: the box gets selected. Look at it Path Traced. Turn it into objects,
   undo that, save the scene and open it again.
12. Drag a Decal onto a wall and an image with transparent parts onto the decal. Make the window larger and
   smaller, and look through a camera: the decal stays. Add Water, scale it and put a cube into it: it mirrors the cube. Add Smoke, Fire, Dust, Sparks, Rain and Snow and play: they move, sparks bounce off a cube, and no rain falls under it. Press Preview in the Inspector: they move without the game. Below the rain the ground is wet and has puddles with rings from drops, and with snow instead, snow lies on all that faces up; below a cube held above the ground it stays dry. Switch off Settle and raise Wetness and Snow in the World tab: they do the same, also Path Traced. Set Come to Once and to Repeat and change each number below it once. Switch to Path Traced: they are there too. Switch on Volume for the Fire and the Smoke: they curl, a cube held above stops them, moving them leaves a trail, and changes show at once while nothing plays. In the Render tab, switch on Fog and Clouds and
   Wind. Switch on Many Lights in a scene with several lamps and raise the Source Radius of one: every lamp casts shadows, and that one soft ones, like in Path Traced. Make one a spot and one a rectangle, turn them, and compare with Path Traced: the lines around the selected lamp show where its light goes. Raise the fog and the clouds in the World tab, change the wind, and play: plants and their
   shadows sway. Put a Cube with Metallic on and a Roughness of 0 in front of the camera, switch on Reflections and Ray Reflections: it mirrors what is behind the camera, and with a Roughness of 0.3 blurred. Switch on Depth of Field, Motion Blur, Contact Shadows and Automatic Exposure, one at a
   time, and play: the first blurs what is far from the middle of the picture, the second what moves.
   Choose each ready-made look in the World tab and change every number of it. Undo it all. With Automatic Exposure
   on, look from a dark place to a bright one: it gets used to it within a second or so.
   Drag a value by its bar, also with Shift, type one with a comma, and leave one with Esc. Search the Inspector,
   the World tab and the Render tab. Find an object, a command and a technique with Cmd K or Ctrl K, and fold the bottom panel.
13. Add a Terrain. Change each of its numbers, press Next beside the seed, put Water just below 0 and a
   Procedural Generation over it, and let a Moving object fall on it. Add a Post Process Volume, set its fog, exposure
   and look, and fly in and out: the picture changes softly. Look at both Path Traced, undo it all, save and open the scene again.
   Press Start beside Sculpt and drag with each of the seven brushes, with Shift and with Cmd or Ctrl, slowly and fast. End a stroke with Esc, undo one,
   change a number of the hills, save, and open the scene again: what was shaped is still there. Clear takes it away.
   Set its Soft Ground, drop a ball and a crate on it and walk over it with the ready-made player and with an animated character: they should leave prints, also after
   walking 50 m away and back, and in Path Traced. Stop: it should be smooth again.
14. Set the body of an object above the floor to Moving. Play, pause, step and stop: it falls, stays on
   the floor and comes back. Do it once with Path Traced too.
   Open `docs/demolition.json` and play: nothing moves by itself. Shoot a wall: it gets a hole with rough edges, and the house stands.
   Shoot the columns below: a part comes down, and with enough of them all of it, with dust and without the picture stopping.
   It should be heard: explosions from afar, glass, brick and concrete differently, and a rumble when a building falls. The share of the
   office that stands is shown at the top. In the World tab, set Seconds under Rubble to 5: small pieces shrink away.
   Shoot a red barrel: the others explode too. Press Stop: everything is whole. Select a wall, change Made Of, Piece Size
   and Inside in the Inspector, where the number of objects in its building is said, undo, and turn Breakable off and on.
15. In File > Connect AI Tools, turn it on and connect a tool. Let it add an object that
    falls, model it, make a material of nodes, import a model, choose Static, set fewer bounces, take a path-traced picture, add a camera, render from it and
   save. Let it put the sun where it is in a city at an hour, stand a house of several objects on a Terrain,
   measure the speed in Realtime, and say where things are while you play. Undo what it did, then turn it off: the tool should lose its connection.
16. Open Agents at the right end of the toolbar. Run an agent that is installed: it should say that it is
    connected to Maximus once you are signed in. Ask it to add an object, and undo that. Its tab shows when it works, waits for an
    answer and is done, also on the button while the panel is closed. Type W, E and R in it: no tool of the editor
    changes. Select an object and click its name below. Open a Terminal, copy and paste with the keys of a terminal, scroll, and
    close both with their x and by closing the window, which asks first while one works: nothing of them still runs. Cancel the question about unsaved changes after that: they go on.
    Agents also work while Connect AI Tools is off, and in a second Maximus.
17. Add a camera, pilot it, move it by dragging, flying and with the wheel, undo, and leave with Esc.
   Pin its preview and select something else. Press F9, also in the full window. Then render two
   cameras from the Render Queue, once in realtime and once path traced, and cancel one. Check Straight Verticals and look up at something tall:
   its edges stay upright, in the preview, in Realtime, Path Traced and the picture. Choose 360° and render: everything around is in it.
   Press T and click two corners, drag from one point to another, and press Esc: the lengths are right.
   Choose another folder there, and save a copy of a picture. The pictures should have the size you chose and the colors of the viewport. Nothing should be replaced.
18. After a change to updates, build two versions with `MAXIMUS_RELEASE=1`, and with
   `MAXIMUS_UPDATE_FROM` and `MAXIMUS_UPDATE_KEY` set to a server on your computer and a key for testing.
   Give the newer one a higher version in `Cargo.toml`, make its list with `.github/update_list.py` and
   sign it like [release.yml](../../.github/workflows/release.yml) does. Update with a changed scene
   open, go back, install on quitting, stop the server halfway, and offer a program that ends right away.
19. After a change to Last Light, run `python3 docs/last_light_game.py` and
   `cargo run --release -- --last-light`. Walk into walls, take the embers, throw a flare and leave through
   the gate.
20. After a change to downloads, click V8 on the start screen, stop it, click again, and let it open. Then
   click it in Assets with a changed scene open.
21. Change a scene, wait half a minute and end Maximus by force. Start it again: the start screen offers the
   unsaved work. Recover it, save it, and start again: nothing is offered. Do it once more, choose Don't Save when
   quitting, and once with two windows of Maximus open at the same time.
22. If the picture changed, retake the pictures at 2560×1440 with `--bench --pictures-only`, then
   scale them down. Those of the editor's window are taken by hand, and `site/pictures.mjs` says how
   the website's are made:
   - `assets/screenshot.png`: the window of the editor with a scene and a selected object, 3840×2400
   - `assets/material-editor.png`: the same window with a material open, 3840×2400. On Linux,
     `WINIT_X11_SCALE_FACTOR=2.6666667` gives a window of that size the usual layout
   - `assets/examples`: frame 270 of `high`, 480×300 with all colors and no
     transparency. `demo` isn't measured, so it is cut out of the editor's window while it plays.
     `v8` is cut out of it too, path traced
   - `assets/shapes`: with `MAXIMUS_TEST_PICTURES` set to a folder, run
     `cargo test pictures_of_the_shapes -- --ignored`, then
     `magick in.png -fill '#1b1d1f' -opaque black -resize 246x162 out.png` for each
   - the other `docs/images`: frame 270 of `none+sun+lights+sky`, `high` and the reference, side by
     side, each 800 pixels wide
   - `docs/images/forest.jpg`: run `docs/forest.py`, then `--reference --open target/forest/forest.json
     --size 3840x2160 --samples 8`, then `docs/denoise.py`. `site/src/assets/forest.jpg` is that picture, and this one is
     1600 pixels wide
   - `docs/images/valley.jpg`: run `docs/valley.py`, then `--reference --open target/valley/valley.json`,
     1600 pixels wide
   - the website: [site/pictures.mjs](../../site/pictures.mjs) and [site/CHECKLIST.md](../../site/CHECKLIST.md)
23. Choose Game > Add Player and play: walk, run, jump, go up stairs and against a wall, push something that is
   Moving, and look around with the mouse. Esc gives the mouse back, and Esc again stops. In the full window, one Esc stops. With a pause menu, Esc opens that first.
   Add a new script to a cube, open its file with a double click, add a piece from the list, write a mistake: its line is
   marked, and Play says what is wrong. Undo it. Drag the file onto another object, change a setting of one of them and play.
   In a new scene, make a script with New Script in Assets and open it: it says that it is on no object, and so does Play. Choose
   an object above the code, and press Play next to it: the object turns.
   Write `loop {}` into `update`: the game stops with a message, and the editor goes on. Save, open the scene again and play.
   Open `docs/coins.json` and find all coins.
   Choose Game > Add Player and Game > Add Ready-Made Object > Add Enemy in a new scene and play: the enemy comes and attacks until the game starts again.
   Put a long, low wall between them: it goes around. Close a ring of walls around the player: it gets in only after a script moves one away.
   Change its speed in the Inspector and play. Add New Game Rules, which need no object, and play.
   Open `docs/outposts.json`, save a copy and choose Game > Export Game: type a name with an umlaut, choose an icon, export and press
   Play there. The game starts in full screen with its name and icon, and with the first level, whichever was open. Press Esc, change
   the quality, the volume, HDR (it says "Not on this screen" on others) and Full Screen with the keys and with the mouse, go on playing, switch to another window and back, quit
   and start it again: what was chosen is still there. Move the folder somewhere else, where it has to start too. Next to `game.json`, `GameFiles` only has `game.pack`
   and the icon, and no image opens from the folder `images` where the game keeps compressed ones. Export again over
   it, and once more without an icon. Do this on each system that the change is about.
   Open `docs/arena.json` and shoot with E: new waves come, and points are counted.
   Add each other ready-made object and play: a character walks around and looks at the player, a pickup is taken, a door opens, and a
   spawner brings enemies. Save the enemy as a reusable object with a right click, drag it from Assets into the scene twice, change the
   color of one and press Update Everywhere: both have it. Change the size of one and put it back where it says Only here. Make a variant, drag it into a second scene, and undo it all.
   Open `docs/outposts.json`, move a scene with a right click on its tab. Choose Game >
   Play From First Scene and go through the first level: find the key and go through the red gate. The coins are still counted in the next one, and Esc leads back.
   `cargo test --release many_levels -- --ignored` plays all of it.
   On a computer without `wasm32-unknown-unknown`, Set Up Rust should add it.
   Connect a game controller and play a `Third Person Game` with it, then the exported game: walk slowly and fast, run by pressing the
   left stick, look around, jump, open the menu with Start, change something in it and go on with B. Pull it out while playing: the
   menu opens. Press a key and a button in turns, and do the same with a controller of another maker and on each system:
   the texts name its own buttons, also after the game starts again. Open the menu while walking: the first row stays chosen. Lead through it with the cross too.
   Make a `Third Person Game`, walk over a checkpoint, stop, play again and press L: it goes on there. Do the same in the exported
   game after closing it. Game > Delete Saved Games makes it start as if nobody had played.
   In a level, choose New Screen in Assets > Screens, for each of Main Menu, Pause Menu and Health and Points, and double click it. Drag parts, change
   their size with and without Alt, drag one into another panel in the tree, press Try, and undo it all. Play: New Game starts it,
   Esc opens the pause menu, and the health bar falls when the player is hurt. Add a screen that opens with a key, with a slider and
   a switch: change them with the mouse, the keys and a controller, stop and play again, and they are as they were. Do all of it in
   the exported game too, with Continue and Load Game once something was saved.
24. Import a character with a skeleton and animations as `.glb`, and another as `.fbx`. Each is one object and shows the start of
   its idle animation. Choose others under Animation in the Inspector and press Preview: they move, also in Path Traced, and the
   line around a selected one follows. Change the speed, where it starts and In Place, undo it all. Import a file with only an
   animation for the same bones and drag it from Assets onto the character: it is in the list. Add several such files at once with Add File. Save and open the scene again.
   Add an `.fbx` animation to a `.glb` character, and the other way around: nobody lies down. Import a building with a door that
   the file moves: it stands still until an animation is chosen. Open a scene from before there were animations: it looks the same.
   Copy a detailed character a few hundred times, each with another start: all move, and neighbors aren't in step.
   Import a character with shape keys (the `_facial.fbx` files of Microsoft Rocketbox have them) and choose a smile under Face in
   the Inspector: it smiles at once, also in Path Traced. Press Preview: it blinks. Let a script call `say` with a voice: its mouth moves while it speaks, and stops with it.
   Press Make It the Player and play: it stands, walks, runs and jumps, turns to where it goes and doesn't slide into the floor.
   Select a cube, choose the character and its hand under Attached and press Move to the Bone. Move the cube, then the character:
   both keep together. Preview, play and Path Traced show it in the hand. Undo it all, save and open the scene again.
   Play with a slope and stairs: each foot stands on what is under it, and the knees bend. Switch off Feet on Ground: they don't.
   Give a character a walk that goes somewhere, a script that does nothing and Moves Object: it walks as far as
   its steps go and stops at a wall. Let an enemy with a skeleton die while it holds something: its body falls, holds it still,
   comes to rest and doesn't tremble. Let it die on stairs and beside a wall. Without Collapses it vanishes, and the player starts again at once. Walk slowly up stairs and a slope with
   Footsteps: it keeps its speed and each step sounds once. Walk into a loose box that stands against a wall: it stops there. Die as the player:
   the body falls, and after 3 seconds the game starts again.
25. Drop a `.wav`, `.ogg`, `.mp3` or `.flac` file on the window and listen to it in Assets > Sounds. Drag it onto a cube and beside
   it, and play with headphones on: it comes from the side where it is, gets quieter as you fly away and ends at the outer line.
   Put a wall between: it gets quieter and duller over a moment. Pause: it stops, and goes on with Play. Stop ends it.
   Try each Shape and Curve, draw a Custom one, and share an Attenuation between two objects. Put a Post Process Volume with the
   echo of a Cave around the camera. In a script, play one with `sound`, `me.sound` and `sound_at`, and fade it out. Take the
   headphones off the computer while it plays: the game goes on, and the sound comes from the speakers. Start Maximus without a
   sound device: it goes on, the Console says why it is silent, and Play tries again.
   Save, move the folder with the sounds, and open it again.
   Open the Mixer below the viewport while several sounds play. Drag the volume of a group, mute one and try Solo: what is heard
   changes at once and without a click, and the meters follow. Add a group inside another, rename it, drag it into another one and
   delete it. Let Music make way for Voices, and try each effect. Set At Once to 1: Heard Now says which sounds have no room. Walk
   away from a sound that repeats and come back: it goes on where it would be. Stop: the mix is still there, and Undo takes it back.
   While it plays, press F2 and Delete on a chosen group. Pause, and move a group into another: nothing is heard until it goes on.
   Open a project from before the Mixer: it has only the Master and sounds as before.
   Close and open the project. Make the panel taller until the strips show their effects.
   Right click a sound in Assets and make a Sound Cue with it. Double click the cue: it opens in a tab. Add more sounds and a
   Random from the list at the right. Press Play a few times: another one plays each time, and its nodes and wires light up.
   Add a Switch and a Parameter with two choices by dragging wires into the empty space, and change the choice in the Preview
   while Loop is on. Drag a number in a node, pull a wire off with Cmd, copy and paste nodes, put a comment around
   some with C, and undo it all. Give the cue to an object, and change the parameter in a script with `set`. Try to delete a
   sound that the cue plays: it says why not.
   In Sounds, choose New and then New Synth, and double click it. Press Play: a tone is heard, and the waveform and the frequencies
   move. Add a Parameter and a Map Range, connect them to the pitch, and drag the parameter in the Preview: the tone follows at once
   and without a click. Put a Filter in between while it plays. Add a Trigger and an Envelope, and press Start in the Preview.
   Choose New Music, add a section and a layer, and drag loops of the same tempo into the grid. Play, and press the play button of
   the other section: it goes there at the next bar, and nothing is off the beat. Let a layer get louder with a parameter and drag
   it. Add a short hit and start it. Let a script do all of this with `set`, `section` and `hit`, and undo every change.
   In the Animation tab, select an object and add a sound at two times with the loudspeaker button. Drag one, choose another sound
   for it and preview the clip: each is heard when the line passes it, also in the game. Give a character with a walk Footsteps
   and press Preview: it is heard when a foot lands, and not while it jumps in the game. Use a cue with a Ground parameter, and walk
   from one material to another. Check Around Camera for an Ambient Sound and play: it comes from other sides each time, and ends
   outside of its range. Set Doppler to 1 and let the object drive past.
   Add a character whose cloak and hair have materials of their own and press Preview: both should swing without getting into the
   body. Turn the wind up, change each value under Cloth and Hair while it moves, take a part away and choose it again with Let a Part Swing.
   After `./get-steam-audio.sh`, check Binaural, put on headphones and turn around: it is heard from behind and above too. Set
   Reflections to 1 and play in a closed room, outside, and with Sounds Like of the walls on Tiles and on Carpet.
