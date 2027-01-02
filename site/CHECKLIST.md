# Website checklist

Go through this for every change to the website before calling it done.

1. **Test it.** The second command opens every page on a phone and a desktop. It
   needs Google Chrome, or another Chromium named in `CHROMIUM`.

   ```sh
   cd site
   npm ci
   npm test
   node test/screens.mjs
   ```
2. **Look at every page** with `npm run preview` (http://localhost:4321/Maximus/), at 390 px and
   1280 px wide. The script only finds sideways scrolling, errors and blurry or
   missing pictures.
3. **Words.** The website shows what the engine can do, not how fast it was measured. Compare what
   the pages say with the engine: presets come from `src/settings.rs`, and what
   techniques, path tracing settings, nodes, keys and AI actions are called and do is read from the engine by `src/engine.ts`.
   Everything else on the feature pages is written by hand: change it when the engine changes.
4. **Pictures.** Pictures of the editor and the demos should be 4K, 3840 pixels wide. `pictures.mjs` makes
   the smaller ones and the parts.
   - the summit at the top, path traced: `pictures.mjs` says how
   - the editor, `src/assets/editor-mountains.jpg`: the whole landscape is open, so its lake and woods are
     in the Hierarchy, Path Traced is on, and the view is that of the picture at the top. Its height maps
     need the branch feature/mountain-ground until that is in main
   - procedural generation, `src/assets/editor-wood.jpg` and `editor-wood-2.jpg`: open the scene of
     `docs/wood.py`, select Fir Wood and switch to Path Traced. The second one has seed 8
   - the yard: the scenes of `docs/yard.py`. `editor-yard.jpg`, `editor-models.jpg`, `editor-animation.jpg`,
     `editor-cameras.jpg` and `editor-cue.jpg` show Old Yard in the editor at a scale of 2.4, `editor-mixer.jpg`
     and `editor-physics.jpg` while it plays, and `editor-physics-after.jpg` once all has landed, switched to Path Traced
   - `city.jpg` is the camera Pavilion of `docs/city/compose.py`, path traced with 16 samples and cleaned with
     `docs/denoise.py`
   - `fire.jpg` is Yard by Night, `rain.jpg` Yard in the Rain, `harbor.jpg` and the `look-*.jpg` the scene of `docs/harbor.py`, drawn with
     `--bench --pictures-only --quick --with none+sun+lights+sky+shadows+culling+lod+gtao+film+volumetrics+lampshadows+contactshadows`.
     Water only shows in realtime. The looks are those of `src/sky.rs`
   - `peaks.jpg` is a part of the summit at the top, 2720x1700 pixels from 900, 230
   - `editor-agents.jpg`: a copy of Indoor at a scale of 2.2 on Static, with a sphere selected, and the Agents panel open
     with all three agents installed
   - `ai-tools.jpg`: Settings > AI Tools, switched off so that it shows no key
   - `balls.jpg`: `docs/materials.py` says how
   - `editor-search.jpg`: Old Yard in Path Traced, with the search open and `light` typed
   - the forest, `src/assets/forest.jpg`: the scene of `docs/forest.py`, drawn with
     `--reference --size 3840x2160 --samples 8`, then cleaned with `docs/denoise.py`. `docs/images/forest.jpg`
     is the same picture, 1600 pixels wide
   - the code and the nodes, cut out of `src/assets/editor-code.jpg` (open `docs/coins.json`, then `coin.rs`,
     with `WINIT_X11_SCALE_FACTOR=1.75`)
     and `assets/material-editor.png`
   - `src/assets/v8.webp`, the engine as the Assets page shows it, without the background

   A new feature page goes into `src/features.ts` and `src/pages/features`. When the editor changes, take
   the pictures that show the change again.
5. **Assets page.** It is switched off: Astro leaves out `src/pages/_assets.astro` because of the `_`. To bring it
   back, revert the commit that renamed it, which also restores its links and the download of its models.
   When it is on: its models are in a GitHub release, made by `models/build.sh`, and `src/models.json` lists
   them. If a model changes, make a new release. `npm run build` downloads what the viewer shows.
   Then run `models/shade.mjs`, which bakes the soft shadows of the viewer into `public/shade`.
6. **Download page.** `src/release.ts` asks GitHub for the newest version when the site is built, and
   `release.yml` builds the site again after each release. To see the page with other releases, save an
   answer of `gh api repos/anilcharles/Maximus/releases` and name the file in `RELEASES_FILE`. If GitHub refuses to answer, put a token in `RELEASES_TOKEN`.
7. **Say what you did not check.**
