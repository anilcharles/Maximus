# Testing before a merge

Every pull request is checked automatically: formatting, clippy, tests, a secret scan, a dependency
audit, builds for macOS and Windows, and a start of the engine on Linux. The Linux run uses a
software graphics card and only checks that the engine keeps running, not how it looks. When the
website or a file it reads changes, the website is built, tested and opened on a phone and a desktop
screen too.

Do these by hand:

1. Run `cargo run --release` and try what you changed.
2. Fly around, resize the window, minimize it and bring it back.
3. Switch to another app while holding a key. The camera should stop, and the mouse should be free.
4. Press P until every preset was shown. The picture should change without a break.
5. If the picture changed, retake the pictures at 2560×1440 with `--bench --pictures-only`, then
   scale them down:
   - `assets/screenshot.png`: `--scene demo`, frame 270, 1280 pixels wide
   - `docs/images/hero.jpg`: `outdoor`, frame 270, 1600 pixels wide
   - the other `docs/images`: frame 270 of `none+sun+lights+sky`, `high` and the reference, side by
     side, each 800 pixels wide
   - the website: [site/pictures.mjs](../../site/pictures.mjs)
