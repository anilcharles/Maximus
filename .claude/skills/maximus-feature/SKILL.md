---
name: maximus-feature
description: What the owner of Maximus wants from its features and interface. Use when adding, changing or planning anything a person sees or uses in Maximus - menus, panels, tools, shortcuts, scenes, Play Game - and when suggesting what to build next.
---

# Building a feature for Maximus

## What the owner asked for

- **A game engine, not a tech demo.** Features are tools for making games. A title screen, a pause
  menu or another test scene is not what "menus" means here.
- **An interface like a real game engine.** Blender was an idea, not the plan. Research how Unity,
  Unreal and Godot do it first, then make the change.
- **Larger work split between subagents** that run in parallel, with small tests.
- **The app in Applications is the one they open.** Update it when the work is done.

## Before writing code

1. Look up in the official documentation how Unity, Unreal and Godot do it: where it is, what it is
   called, which key it has. Use what they agree on.
2. Look at how the editor does something similar:
   - `src/editor.rs`: every action is a `Command`, used by menus, buttons and keys alike
   - `src/editor_ui.rs`: the menus and panels
   - `src/editor_windows.rs`: the start screen and settings, and `CONTROLS`, the list in Help >
     Keys and Mouse
   - `src/camera_ui.rs` and `src/picture_ui.rs`: cameras, screenshots and the Render Queue
   - `src/widgets.rs` and `src/icons.rs`: colors, controls and icons. Use these, don't make new ones
   - `src/document.rs`: what a scene file holds
3. If the request can be read in two very different ways, ask one short question first.

## Rules

- A person can do it in the editor, without writing Rust or using the command line.
- It can be undone, and it is saved in the scene file. Scenes saved earlier still open.
- An AI tool can do it too: add it to `src/tools.rs` (modelling: `src/mesh_tools.rs`, materials: `src/material_tools.rs`, generators: `src/procedural_tools.rs`, terrain and volumes: `src/scenery_tools.rs`, smoke, fire and rain: `src/particle_tools.rs`, sounds: `src/sound_tools.rs`, `src/made_tools.rs` and `src/mixer_tools.rs`, screens: `src/screen_tools.rs`, code: `src/script_tools.rs`), by numbers and
  names instead of the mouse. Tests stop working when a new `Command`, property or part of a scene has no tool.
- It has a menu entry. If it has a key, the menu shows it and `CONTROLS` lists it.
- Follow their conventions, but don't copy their icons, logos or code.
- Keys must work on a German Mac keyboard. Avoid the backtick, and keys that a Mac doesn't have.

## The layout

Decided on 29 December 2026 from the documentation of all three, and approved by the owner as a
mockup. Refined with the owner's approval on 31 December 2026. Keep to it.

- **Toolbar** across the top: save, undo and redo; a field that finds anything (Cmd K); Play, Pause, Step and Stop in the middle;
  Render Queue, quality and Agents on the right.
- **Hierarchy** on the left: search, an add button, icons, an eye to hide, rename, a right-click menu.
- **Viewport** in the middle: icon tools, snapping, the speeds of the camera and of scrolling, views, and a choice of Realtime, Path
  Traced or Static (like Realtime, with the game paused, and only drawn again when something changes).
- **Inspector** on the right, full height: sections that fold (Transform, Material, Light), X Y Z in
  one row, and an arrow that resets a changed value. World and Render are tabs beside it. Each of the three
  has a search. Numbers with limits are bars that are dragged or clicked to type, never sliders
  with a handle. Sections where nothing is set start folded. Add Script and
  Add Sound are below the last section. Render has the techniques in groups,
  with what they cost.
- **Agents** at the far right, right of the Inspector, full height (Shift Cmd B): a tab for each AI agent or terminal, a
  page that starts them, and below the name of the selected object and Undo. Closed until it is opened. Approved by the owner
  as a mockup on 1 January 2027.
- **Assets, Console, Animation and Mixer** along the bottom. Assets can be dragged into the scene. Files are
  imported into Assets first and placed from there. Where a panel lets a person choose a new file, it
  is imported into Assets too. No file gets into a scene without being there. The panel
  folds to its tabs (Cmd B).
- **Cameras** follow Unreal: a big camera body in the scene, Pilot, previews with a pin, and a menu in
  the viewport. Screenshots and the Render Queue save PNG files.
- **Playing** happens inside the editor. Stop puts everything back as it was, except what was changed
  in the Mixer.
- **Sound Cues** open in a tab of their own, like materials, with the same nodes: preview and details at
  the left, the list of nodes at the right. Synths have the same. Music has a grid there, with sections
  as columns and layers as rows, and no list.
- **Screens** (menus, health bars) open in a tab too: the tree of their parts at the left, the picture in
  the middle, where parts are dragged, and the details at the right. Try lets buttons be pressed there.
- **Keys:** Q W E R for select, move, rotate and scale; T to measure; F to focus; Cmd or Ctrl D to duplicate; hold
  W A S D to move, also with the right mouse button to fly (a short tap on W is the Move tool, and the
  wheel sets the speed while flying); drag to turn around.
- **Look:** a professional tool. Neutral dark grays, blue for what is selected in lists, orange
  only for the logo and the outline in the viewport. No gold, no ornaments, no game-menu effects.
- Render choices and recent projects are remembered.

## Done means

1. Tried in the real window, not only in tests. Look at a screenshot.
2. The checks in `CONTRIBUTING.md` pass, and the checklists that fit are followed.
3. The `critic` and `match-checker` subagents have run, as `CLAUDE.md` asks, and what `critic` marked
   **now** is built.
4. The installed app is updated with the `update-app` skill.
5. The answer says in plain words what works, what was not checked, and what is still missing.

Then follow `how-we-work` to the merge.
