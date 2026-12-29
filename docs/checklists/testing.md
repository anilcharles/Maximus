# Testing before a merge

Every pull request is checked automatically: formatting, clippy, tests, a secret scan, a dependency
audit, builds for macOS and Windows, and a start of the engine on Linux. The Linux run uses a
software graphics card and only checks that the engine keeps running, not how it looks.

Do these by hand:

1. Run `cargo run --release` and try what you changed.
2. Fly around, resize the window, minimize it and bring it back.
3. Switch to another app while holding a key. The camera should stop, and the mouse should be free.
4. Press P until every preset was shown. The picture should change without a break.
5. If the picture changed, retake `assets/screenshot.png`, `docs/images` and the pictures of the website
   ([how](../../site/pictures.mjs)).
