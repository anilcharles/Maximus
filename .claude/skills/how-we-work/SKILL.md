---
name: how-we-work
description: How work on Maximus is organised - GitHub issues for every finding and future feature, and which model does which job (review, writing issues, filing them, watching CI). Use when starting or finishing a piece of work, reviewing a change, filing an issue, or watching CI.
---

# How we work on Maximus

Work is tracked in GitHub issues at `anilcharles/Maximus`. Use `gh`.

## Who does what

Each job has its own agent in `.claude/agents/`, which sets the model. Start it by name with the Agent
tool.

| Agent | Model | What it does |
|---|---|---|
| `visual-designer` | Opus, low effort | Makes a clickable mockup. Writes no engine code |
| `code-reviewer` | Opus, low effort | Reads the diff and reports real problems. Changes nothing |
| `match-checker` | set in its file | Checks that docs, website and pictures still match the engine |
| `issue-writer` | Sonnet | Turns findings and feature ideas into issue texts |
| `issue-filer` | Haiku | Looks for duplicates, then creates the issues with `gh` |
| `ci-watcher` | Haiku | Watches CI and reports what failed, with the log lines |

The main session writes the code, or splits larger work between subagents that run in parallel.

## The steps

**Stop** marks where to wait for the owner.

1. **Issue.** Every bug or feature starts as one: `issue-writer` writes it, the main session checks the
   text, `issue-filer` files it. `gh issue list` shows what is open.
2. **Mockup**, only for a new screen or a visible redesign. The `visual-designer` agent makes it, and
   the owner gets it as a private Claude artifact. **Stop** until the owner approves it.
3. **Build** on a branch. Follow `maximus-feature` for anything a person sees.
4. **Test.** Run the checks in `CONTRIBUTING.md`, and try the change in the real window.
5. **Review** the finished diff with `code-reviewer`. Give it the commit range, not what you expect it to find.
   `match-checker` runs too, as `CLAUDE.md` asks. Fix what belongs to this change. Everything else
   becomes an issue.
6. **Update the app** with `update-app`, so the owner can try it.
7. **Stop** until the owner says to push. Then commit, push and open a pull request with
   `Closes #12` in it.
8. **Watch CI** with `ci-watcher`. It reports; the main session fixes.
9. **Merge** once every check has passed and the review findings are dealt with. That closes the
   issue. No need to ask.
   **Never merge a release pull request** (`chore: release ...`, `chore(main): release ...`). Only the
   owner merges those. Say that it is ready, and leave it.

## An issue

- A title that says what is wrong or wanted, in plain words.
- **Bug:** what happens, what should happen, how to see it, and `file:line`.
- **Feature:** what a person can do afterwards, why, and how to tell that it is done.
- One problem for each issue. Label it `bug` or `enhancement`.
- Check first: `gh issue list --state all --search "words"`. Add to an existing issue instead of
  making a second one.

The repository is public. Never put names, email addresses, paths from someone's computer, keys or
unreleased plans in an issue. Report a security problem to the owner, not in an issue.
