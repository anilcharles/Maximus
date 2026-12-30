# Maximus

A 3D game engine in Rust. The website is in `site`.

## Workflow

One agent does everything: this session. Never start subagents. For every change, do these steps in
order. Questions and read-only work skip this.

1. **Plan, shown visually.** Before writing code, show the plan as a picture: a mockup for anything
   a person sees, a simple diagram for everything else. Wait for the owner's OK.
2. **Issue.** Look for an open one with `gh issue list --search "words"`. If there is none, create it
   with `gh issue create`: what is wrong or wanted, and how to tell that it is done. The repository
   is public, so leave out names, emails, local paths and keys.
3. **Implement** on a branch from `main`. Run the checks below, and look at visible changes in the
   running app.
4. **Pull request** to `main`. The title starts with `feat:`, `fix:`, `docs:`, `ci:`, `test:`,
   `refactor:` or `chore:`, because it decides the next version. Put `Closes #<issue>` in the text.
5. **Watch CI** with `gh pr checks <number> --watch`, in the background.
   - **Passed:** squash and merge to `main`.
   - **Failed:** read the log with `gh run view <run> --log-failed`, fix the cause, push and watch
     again. Never skip or weaken a check to make it pass. If the same check still fails after three
     fixes, stop and tell the owner.
6. **Shut down.** Stop everything this session started, give the pull request link in one or two
   lines, and end. Start nothing new.

Only the owner merges release pull requests (`chore: release ...`, `chore(main): release ...`).

## What the owner wants

This applies to anything a person sees or uses: menus, panels, tools, shortcuts, scenes, Play Game,
and suggestions for what to build next.

- **A game engine, not a tech demo.** Features are tools for making games. A title screen, a pause
  menu or another test scene is not what "menus" means here.
- **An interface like a real game engine.** Blender was an idea, not the plan. Before planning, look up
  in the official documentation how Unity, Unreal and Godot do it (where it is, what it is called,
  which key it has), and use what they agree on. Don't copy their icons, logos or code.
- **The app in Applications is the one they open.** After a change to the engine, update it with the
  `update-app` skill (on the Mac).

Every feature:

- A person can do it in the editor, without writing Rust or using the command line.
- It can be undone, and it is saved in the scene file. Scenes saved earlier still open.
- An AI tool can do it too: add it to `src/tools.rs` (modelling: `src/mesh_tools.rs`, materials: `src/material_tools.rs`), by numbers and
  names instead of the mouse. Tests stop working when a new `Command`, property or part of a scene
  has no tool.
- It has a menu entry. If it has a key, the menu shows it and `CONTROLS` (in `src/editor_windows.rs`)
  lists it.
- Keys must work on a German Mac keyboard. Avoid the backtick, and keys that a Mac doesn't have.

### Editor layout

Decided from the documentation of all three, and approved by the owner as a mockup. Keep to it.

- **Toolbar** across the top: save, undo and redo; Play, Pause, Step and Stop in the middle;
  Render Queue and quality on the right.
- **Hierarchy** on the left: search, an add button, icons, an eye to hide, rename, a right-click menu.
- **Viewport** in the middle: icon tools, snapping, views, and a choice of Realtime, Path
  Traced or Static (one moment, path traced, with the game paused).
- **Inspector** on the right, full height: sections that fold (Transform, Material, Light), X Y Z in
  one row, and an arrow that resets a changed value. World and Render are tabs beside it.
- **Assets, Console and Animation** along the bottom. Assets can be dragged into the scene.
- **Cameras** follow Unreal: a big camera body in the scene, Pilot, previews with a pin, and a menu in
  the viewport. Screenshots and the Render Queue save PNG files.
- **Playing** happens inside the editor. Stop puts everything back as it was.
- **Keys:** Q W E R for select, move, rotate and scale; F to focus; Cmd or Ctrl D to duplicate; hold
  the right mouse button and use W A S D to fly; drag to turn around.
- **Look:** a professional tool. Neutral dark grays, blue for what is selected in lists, orange
  only for the logo and the outline in the viewport. No gold, no ornaments, no game-menu effects.
- Render choices and recent scenes are remembered.

## Checks

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cd site && npm ci && npm test    # only if the website changed
```

Start the engine with `cargo run --release`.
