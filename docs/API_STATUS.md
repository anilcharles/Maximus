# Status of the game API

What there was for people who write games before the game API was built (30 December 2026, commit `4722d01`).
[STATUS.md](STATUS.md) describes the engine as a whole.

| Question | Answer |
|---|---|
| Language | Rust, edition 2024. So the work could go on |
| ECS library | None. Objects were a list in the scene |
| Public API | None. Maximus was a program and not a library, so no other project could use it |
| Ways to make a game | Build and animate a scene in the editor, and press Play |
| What Play did | Showed the scene over time. There was no way to add logic, input or rules |
| Files | Scenes as JSON with a version number. A running scene didn't notice when its file changed |
| Text on the screen | Only the editor's own interface |

## What was decided from this

- The ECS is `bevy_ecs` 0.20, as the brief says for an engine without one. Milestone 1 chose the same library for
  the engine's own core, so there is one ECS and not two.
- Maximus became a library with a small program on top. The editor works as before.
- Games get their own world. In each frame the engine copies what is visible in it to the renderer, which knows
  nothing about games.

[API_DECISION.md](API_DECISION.md) explains the style of the API, and [WRITING_GAMES.md](WRITING_GAMES.md) how to
use it.
