# How games are written: the decision

**Games are written in style C: plain data, plain functions, and prefabs, events and state machines on top.**
The measurements don't clearly favour another style. They do show what C costs, and that is below too.

## What was compared

The same small game three times: the player moves and shoots, enemies follow the player, take damage and die, and
there is a score. The code is in [`experiments/api-styles`](../experiments/api-styles).

- **A, plain ECS:** components and systems from `bevy_ecs`, without the engine's prefabs, events and states.
- **B, objects:** each object has its own `update` method and reaches the others through the scene.
- **C, chosen:** A, with prefabs, events and state machines.

## Results

Measured on a cloud computer with Linux, 4 cores of an Intel Xeon at 2.30 GHz. **These are not times of an
M1 Max**, and only the comparison between the columns means something. Frame times are the game's logic alone,
without drawing, in a release build: 10 seconds of play at 60 frames per second, three times. Ranges are
from several runs.

| | A, plain ECS | B, objects | C, chosen |
|---|---|---|---|
| Lines of code | 173 | **96** | 127 |
| 10 enemies, average | 0.001 ms | below 0.001 ms | 0.001 to 0.002 ms |
| 10,000 enemies, average | **0.14 to 0.17 ms** | 0.21 ms | 0.17 ms |
| 10,000 enemies, slowest 1% | 0.33 to 0.50 ms | 0.37 to 0.38 ms | 0.39 ms |
| 10,000 enemies, worst frame | 2.0 to 2.2 ms | **0.5 ms** | 2.1 to 2.2 ms |
| Building again after a small change | 0.99 to 1.00 s | **0.92 to 0.93 s** | 1.02 to 1.07 s |

| On an M1 Max | A | B | C |
|---|---|---|---|
| Everything above | not measured yet | not measured yet | not measured yet |

Lines are without blank lines, comments and the part that measures.

### Compiler errors

| Mistake | A and C | B |
|---|---|---|
| A parameter that isn't one | "this is not a system", with a list of what is allowed | Doesn't apply |
| `.on_update(hurt())` | The same, and "write the name of the function without `()`" | Doesn't apply |
| A forgotten `#[derive(Event)]` or `#[tuning]` | Names the struct and the line to add | Doesn't apply |
| A forgotten `#[derive(Component)]` in a tuple | **Unclear:** names the whole tuple, not the struct | Doesn't apply |
| Using the scene while holding another object | Can't happen | A borrow error (E0503), which is hard for beginners |
| Two queries for the same data | Builds, and stops at the start with an explanation | Doesn't apply |
| A mistyped name of a kind of object | Doesn't build | Builds, and nothing happens (from reading the code, not tried) |

## Why C

- **It stays simple when the game grows.** In B every object can change every other, so the rules of the game are
  spread over all of them. In C, what damage does is in one function. A new kind of enemy or a crate that breaks
  is a new set of components, without new logic.
- **Many enemies are cheaper.** With 10,000, C took about a fifth less time on average than B.
- **Tools and AI agents can check it.** A system names everything it reads and changes in its parameters, and
  the compiler checks it.
- **It is about a quarter shorter than A** and reads better, for about the same time per frame.

## What speaks for B

- It is the shortest, and it builds a little faster. Its lead in lines is partly the comparison's: its objects have
  health and a kind built in, it keeps the score by reading it back from the text, and its setup leaves
  out the light and the text.
- Its worst frame is shorter. In A and C the worst frame is probably the first one, which makes all
  enemies. That was not checked.
- For one thing with its own behaviour, an object reads well. State machines take that place in C, as in
  [`examples/boss_fight.rs`](../examples/boss_fight.rs).

## Other decisions

- **Systems run in the order they are written, on one core.** `bevy_ecs` can spread systems over all cores, but
  for these games that took longer: 0.29 to 0.33 ms with 10 enemies instead of 0.001, and 0.56 to 0.59 ms with
  10,000 instead of about 0.17. A fixed order is also easier to understand. One system with a lot to do can use all
  cores with `par_iter_mut`.
- **Events and states need no registration.** Using one in a system is enough, so there is
  nothing to forget.
- **States change at the start of the next frame**, so all systems of one frame see the same state.
- **A wrong text file never stops a game.** It goes on with the old values and shows the mistake.

## Measuring again

```sh
cd experiments/api-styles
cargo build --release
for style in a_systems b_objects c_chosen; do cargo run --release --bin $style -- --measure; done
./compile_times.sh
```
