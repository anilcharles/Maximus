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

## Checks

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cd site && npm ci && npm test    # only if the website changed
```

Start the engine with `cargo run --release`.
