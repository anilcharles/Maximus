# Contributing to Maximus

## Develop

You need [Rust](https://rustup.rs) and a C++ compiler, for the library that simplifies meshes. On
macOS the C++ compiler comes with Xcode's command line tools, and on Windows with Visual Studio.
On Linux, building also needs `libasound2-dev` (`alsa-lib-devel` on Fedora) for sound, and opening
and saving scenes needs `zenity` or `xdg-desktop-portal`.

```sh
cargo run --release                          # start the engine
cargo test                                   # run the tests
cargo test -- --ignored                      # the tests that need a graphics card
cargo clippy --all-targets -- -D warnings    # find common mistakes
cargo fmt --all                              # format the code, also in macros
```

The four games in `examples` start with `cargo run --example shooter` and the like. What games use from the
engine is in `src/game`, and its derives are in `macros`.

The rules of `last_light` have contracts, which [Kani](https://github.com/model-checking/kani) proves on Linux
and macOS. After a change to them:

```sh
cargo install --locked kani-verifier && cargo kani setup    # once
kani examples/last_light/rules.rs -Z function-contracts --target-dir target/kani    # a few minutes
```

To see which graphics card is used, start it with `RUST_LOG=maximus=info`.

## The website

The website is in `site`, made with [Astro](https://astro.build). You need Node.js 22.

```sh
cd site
npm ci
npm run dev                                  # http://localhost:4321/Maximus/
npm test                                     # links, and that it matches the engine
```

Go through the [website checklist](site/CHECKLIST.md) before calling a change to it done.
[pages.yml](.github/workflows/pages.yml) publishes it from `main`. That needs one setting, once:
**Settings → Pages → Source: GitHub Actions**.

## Making a change

1. Make a branch and open a pull request to `main`.
2. Give the pull request a title in this form. It becomes the commit message, and decides the
   next version:
   - `fix: …` for a bug fix (0.1.0 → 0.1.1)
   - `feat: …` for a new feature (0.1.0 → 0.2.0)
   - `feat!: …` for a change that breaks existing use (before 1.0: 0.1.0 → 0.2.0)
   - `docs: …`, `ci: …`, `test: …`, `refactor: …` or `chore: …` for the rest; these release nothing
3. Wait for the checks to pass, then squash and merge.

## Checklists

- [Testing before a merge](docs/checklists/testing.md)
- [Reviewing a change](docs/checklists/reviewing-a-change.md)
- [Changing the website](site/CHECKLIST.md)

## Releases

[release-please](https://github.com/googleapis/release-please) reads the commit messages on
`main` and keeps one release pull request open, with the next version and its changelog. Merging
it creates the release, and [release.yml](.github/workflows/release.yml) attaches the engine for
macOS (Apple silicon), Windows and Linux.

release-please needs one setting, once: **Settings → Actions → General → Allow GitHub Actions to
create and approve pull requests**.

GitHub does not start the checks on a pull request that release-please opens. To run them, close
that pull request and open it again.
