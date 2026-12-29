# Contributing to Maximus

## Develop

You need [Rust](https://rustup.rs) and a C++ compiler, for the library that simplifies meshes. On macOS
both compilers come with Xcode's command line tools, on Windows with Visual Studio's C++ tools.

```sh
cargo run --release                          # start the engine
cargo test                                   # run the tests
cargo clippy --all-targets -- -D warnings    # find common mistakes
cargo fmt                                    # format the code
```

To see which graphics card is used, start it with `RUST_LOG=maximus=info`.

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

## Releases

[release-please](https://github.com/googleapis/release-please) reads the commit messages on
`main` and keeps one release pull request open, with the next version and its changelog. Merging
it creates the release, and [release.yml](.github/workflows/release.yml) attaches the engine for
macOS (Apple silicon), Windows and Linux.

release-please needs one setting, once: **Settings → Actions → General → Allow GitHub Actions to
create and approve pull requests**.

GitHub does not start the checks on a pull request that release-please opens. To run them, close
that pull request and open it again.
