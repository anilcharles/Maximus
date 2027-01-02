---
name: how-we-work
description: How work on Maximus is organised - GitHub issues for every finding and future feature, and which model does which job (review, criticism, writing issues, filing them, watching CI). Use when starting or finishing a piece of work, reviewing a change, filing an issue, or watching CI.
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
| `critic` | Opus, medium effort | Judges a finished feature against the best engines and the needs of a full game |
| `match-checker` | set in its file | Checks that docs, website and pictures still match the engine |
| `issue-writer` | Sonnet | Turns findings and feature ideas into issue texts |
| `issue-filer` | Haiku | Looks for duplicates, then creates the issues with `gh` |
| `ci-watcher` | Haiku | Watches CI and reports what failed, with the log lines |

The main session writes the code, or splits larger work between subagents that run in parallel.

## How much process

Taken from Requara, the owner's other project: the flow is sized to the work.

- **Small fix, text or settings:** issue, fix, tests, pull request, merge. No extra agents.
- **Change to the engine:** the same, with `code-reviewer` and `match-checker` before the pull request.
- **New feature, or one made clearly better:** as for the engine, with `critic` as well, before the other two.
- **New screen or changed look:** a mockup first, then as for a new feature.

Split bigger work by the files it touches, and give each part its own agent and git worktree. Never two
agents in one file. Don't start an agent for something that takes a minute.

## The steps

Once the owner has asked for something, carry it through to the merge without asking at each step.
Ask only about what can't be found out, costs money or puts data at risk.

1. **Issue.** Look for an open one first. For a small fix the main session writes it itself. Otherwise
   `issue-writer` writes it, the main session checks the text and `issue-filer` files it.
2. **Mockup**, only for a new look. `visual-designer` makes it, and the owner gets it as a private
   Claude artifact. **Wait until the owner approves it.**
3. **Build** on a branch from `main`, named as in `CONTRIBUTING.md` (`feature/...`, `bugfix/...`).
   Follow `maximus-feature` for anything a person sees.
4. **Test.** Run the checks in `CONTRIBUTING.md`, and try the change in the real window.
5. **Criticism**, for a feature. Once it works, run `critic` with the commit range, what the owner
   asked for and turned down, and pictures of it working if you have them. Then get further with what it says:
   - Build what it marks **now**, and run it once more, on those points only. Two rounds at most.
   - Put everything marked **next** or **later** into one issue for the feature, not one for each point.
   - If you disagree with a point, say why in the pull request. Don't drop it silently.
   - Tell the owner its verdict and the biggest gap that is left, in plain words.
6. **Review** as above. Give the reviewers the commit range, not what you expect them to find. Fix what
   belongs to this change. Everything else becomes an issue.
7. **Pull request.** The title is a conventional commit (`feat:`, `fix:`, `docs:`, `ci:`), because
   release-please reads it. Write `Closes #12` in the text.
8. **Auto-merge.** Once the review is done, turn on auto-merge with squash, so GitHub merges when the
   required checks pass. In a cloud session:
   `gh api -X PUT repos/anilcharles/Maximus/pulls/N/ccr/auto_merge -f merge_method=squash`.
   Elsewhere: `gh pr merge N --auto --squash`. `Build website` is not a required check, so if the
   pull request runs it, wait for it to pass first.
9. **Watch it until it is merged.** After every push, ask for the checks yourself; don't rely on a
   notification. This works in cloud sessions too, where GraphQL is refused:
   `gh api repos/anilcharles/Maximus/commits/SHA/check-runs --jq '.check_runs[] | [.name, .status, .conclusion] | @tsv'`
   and `gh api repos/anilcharles/Maximus/pulls/N --jq '[.state, .merged, .mergeable_state]'`.
   If a check fails, fix the cause and push again. If `main` has moved and there is a conflict, fix it.
   After the merge, check the runs on `main`.
10. **Update the app** with `update-app` if the engine changed.

## What only the owner merges

- **Release pull requests** (`chore: release ...`, `chore(main): release ...`). Never merge one. Say
  that it is ready and give the link. Its checks only start after it is closed and opened again.
- Pull requests that Claude didn't open, such as those from Dependabot.

## Reporting

Short, in plain words, with the full link of every pull request. Never say that something works
without having checked it, and say what wasn't checked.

## An issue

- A title that says what is wrong or wanted, in plain words.
- **Bug:** what happens, what should happen, how to see it, and `file:line`.
- **Feature:** what a person can do afterwards, why, and how to tell that it is done.
- One problem for each issue, except what `critic` found about one feature, which stays together.
  Label it `bug` or `enhancement`.
- Check first: `gh issue list --state all --search "words"`. Add to an existing issue instead of
  making a second one.

The repository is public. Never put names, email addresses, paths from someone's computer, keys or
unreleased plans in an issue. Report a security problem to the owner, not in an issue.
