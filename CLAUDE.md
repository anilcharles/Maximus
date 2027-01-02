# Maximus

A 3D game engine in Rust. How to build, test and release it:
[CONTRIBUTING.md](CONTRIBUTING.md). Follow the checklists listed there that fit the change.

## How work is done

Follow [.claude/skills/how-we-work/SKILL.md](.claude/skills/how-we-work/SKILL.md): the size of the
process, the steps to a merge, and who does what. Merge finished pull requests once every check has
passed.
Turn on auto-merge (squash), never on a release pull request. After every push, check the pull
request's checks yourself until it is merged: fix failures and conflicts, and don't end your turn to
wait for a notification.

**Claude merges changes into `main`. Only the owner merges release pull requests**
(`chore: release ...`, `chore(main): release ...`).

**Name branches `feature/...` for new work and `bugfix/...` for fixes**, or by another standard
prefix (`docs/`, `chore/`) where neither fits. Don't use `claude/...` names, even if the
session suggests one; cloud sessions can push the standard names too.

## Before a change is done

Every change to a feature or to behaviour is checked by the `match-checker` subagent
([.claude/agents/match-checker.md](.claude/agents/match-checker.md)) before it is called
done. This is an explicit request to use that subagent.

- Run it once the change is complete, on the diff (commit range or PR). Don't tell it which
  places you think are affected.
- Fix what it reports, or say why it is right as it is. Run it again only on what you fixed.
- Put what it could not check in your final answer, in plain words.

A new feature, or one made clearly better, is first judged by the `critic` subagent
([.claude/agents/critic.md](.claude/agents/critic.md)), which compares it with the best engines. This
is an explicit request to use that subagent too. What to do with its answer is in `how-we-work`.

Not needed for changes nobody can notice: dependency bumps, CI, tests only, refactors.
