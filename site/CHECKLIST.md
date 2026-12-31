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
4. **Pictures.** The home page's big editor picture is `src/assets/editor-forest.jpg`, the code tab is `src/assets/editor-code.jpg` (open `docs/coins.json`, then `coin.rs`), the material editor comes from `assets`, the forest from `docs/images`. Pictures of the editor and the demos should be 4K, 3840 pixels wide. `editor-forest.jpg` isn't yet. If the engine
   draws the gallery differently, make it again: see `pictures.mjs`.
5. **Assets page.** Its models are in a GitHub release, made by `models/build.sh`, and `src/models.json` lists
   them. If a model changes, make a new release. `npm run build` downloads what the viewer shows.
   Then run `models/shade.mjs`, which bakes the soft shadows of the viewer into `public/shade`.
6. **Say what you did not check.**
