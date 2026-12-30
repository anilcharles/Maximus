# Contributing to Maximus

## Develop

You need [Rust](https://rustup.rs) and a C++ compiler, for the library that simplifies meshes. On
macOS the C++ compiler comes with Xcode's command line tools, and on Windows with Visual Studio.
On Linux, opening and saving scenes, and choosing a folder for pictures, also needs `zenity` or `xdg-desktop-portal`.

```sh
cargo run --release                          # start the engine
cargo test                                   # run the tests
cargo test -- --ignored                      # the tests that need a graphics card
cargo clippy --all-targets -- -D warnings    # find common mistakes
cargo fmt                                    # format the code
```

Static pictures are cleaned up by [Open Image Denoise](https://www.openimagedenoise.org), which is too
large for this repository. `./get-denoiser.sh` puts it into `target/oidn`, on Windows from Git Bash.
It has files for Macs with Apple silicon, and for Windows and Linux with 64-bit Intel or AMD processors.
Everything else works without it.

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

### Updates

The last step of a release attaches `maximus-update.txt`: the version, what is new, and the size and
hash of each download, signed. Installed copies read it from the newest release, and only accept it with
a signature from a key in [assets/update-key.pub](assets/update-key.pub), which is built into them. To
set this up, once, before the first release that should be able to update itself:

```sh
ssh-keygen -t ed25519 -N "" -C "Maximus updates" -f maximus-update-key
gh secret set UPDATE_SIGNING_KEY < maximus-update-key
mv maximus-update-key.pub assets/update-key.pub    # commit this one
```

Then keep `maximus-update-key` somewhere safe outside the repository, such as a password manager, and
delete the file. Who has it can send a program to everyone who uses Maximus, and without it,
installed copies can't be updated any more. Without the secret, a release has no list and isn't offered.

To change the key, add the new one on a second line of `assets/update-key.pub` and release that with the
old key. Later releases can use the new one. Copies that never got that release in between have to be
downloaded again by hand.

When the format of saved scenes changes in a way that older versions can't read, raise `VERSION` in
[src/document.rs](src/document.rs). The update window then says so, and originals are kept.

The Mac app isn't notarized by Apple, which needs a paid developer account. So macOS blocks it the
first time, until **System Settings > Privacy & Security > Open Anyway**.

### Checks on the release pull request

GitHub does not start the checks on a pull request that release-please opens. To run them, close
that pull request and open it again.
