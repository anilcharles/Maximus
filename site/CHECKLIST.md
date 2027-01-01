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
   the pages say with the engine: presets and techniques come from `src/settings.rs`.
4. **Pictures.** Pictures of the editor and the demos should be 4K, 3840 pixels wide. The home page has:
   - the summit at the top and the valley, path traced: `pictures.mjs` says how. The valley isn't in 4K yet
   - the editor, `src/assets/editor-mountains.jpg`: the whole landscape is open, so its lake and woods are
     in the Hierarchy, Path Traced is on, and the view is that of the picture at the top. Its height maps
     need the branch feature/mountain-ground until that is in main
   - the code and the nodes, cut out of `src/assets/editor-code.jpg` (open `docs/coins.json`, then `coin.rs`, with `WINIT_X11_SCALE_FACTOR=1.75`)
     and `assets/material-editor.png` by `node pictures.mjs --parts`
   - `src/assets/v8.webp`, the engine as the Assets page shows it, without the background

   If the engine draws the gallery differently, make it again with `pictures.mjs`.
5. **Assets page.** Its models are in a GitHub release, made by `models/build.sh`, and `src/models.json` lists
   them. If a model changes, make a new release. `npm run build` downloads what the viewer shows.
   Then run `models/shade.mjs`, which bakes the soft shadows of the viewer into `public/shade`.
6. **Say what you did not check.**
