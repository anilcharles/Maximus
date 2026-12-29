# Website checklist

Go through this for every change to the website before calling it done.

1. **Test it.** The second command opens every page on a phone and a desktop, light and dark. It
   needs Google Chrome, or another Chromium named in `CHROMIUM`.

   ```sh
   cd site
   npm ci
   npm test
   node test/screens.mjs
   ```
2. **Look at every page** with `npm run preview` (http://localhost:4321/Maximus/), at 390 px and
   1280 px wide, light and dark. The script only finds sideways scrolling, errors and blurry or
   missing pictures.
3. **Drag the comparison** on the first page, with the mouse, a finger and the arrow keys. Try every
   scene, and both pictures to compare with.
4. **Numbers and names.** Presets and techniques come from `src/settings.rs`, and results from the
   table under "Presets" in `docs/rendering-experiments.md`. These are written by hand, so compare
   them with the report: the savings under "What was kept" and the list of what is missing
   (`src/pages/index.astro`), what each scene contains (`src/engine.ts`), how it is measured
   (`src/pages/rendering.astro`), and the preset table in the README.
5. **Pictures.** If the engine draws differently, make them again: see `pictures.mjs`.
6. **Say what you did not check.**
