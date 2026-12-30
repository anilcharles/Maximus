# Results of milestone 1

**The times on the M1 Max are not measured yet, so no speed target is confirmed.** Pictures, tests and
the check for late pipelines were done on Linux with a software graphics card. It draws the same
pictures, but its times say nothing about a real one, so none are given here.

## Targets

| Target, on an M1 Max at 1920×1080 | Result |
|---|---|
| No frame over 16.6 ms in 10 minutes | **Not measured** |
| Bounced light reacts smoothly when the light moves | In a test at 160×90, the floor's brightness changes by less than 2% from one frame to the next, with both methods. **Not seen on a real screen** |
| A red wall visibly tints nearby objects | Yes, with both methods. See the pictures, and the test `walls_tint_what_is_near_them` |
| A small change to the code runs in under 2 s | **Not measured** |
| Nothing is compiled while playing | None of the engine's own pipelines, also when the scene or the technique changes. The same test checks it. What MetalFX does inside is Apple's and can't be counted |

## Speed and memory

| Method | Frame average | Slowest 1% | Worst | GPU time | GPU memory |
|---|---|---|---|---|---|
| A: `probes` | not measured | not measured | not measured | not measured | not measured |
| B: `screengi` | not measured | not measured | not measured | not measured | not measured |

To fill this in, on the Mac, plugged in and with other apps closed:

```sh
cargo run --release -- --long-run 600                      # both methods, 10 minutes each
cargo run --release -- --demo --frame-log target/demo.csv  # with the window, MetalFX and the screen
```

The first one writes `target/long-run/report.md`, with a file of every frame's times for each method.
For the time of a small change, touch `src/probes.rs`, then run `time cargo build --release`.

## Pictures

The demo room at 960×540, compared with 256 path-traced samples for each pixel. FLIP is 0 for the same picture
and 1 for the most different. Part of what remains is the noise of the path-traced picture.

| Method | FLIP after 3 s | FLIP after 8 s |
|---|---|---|
| None, only the sky | 0.862 | 0.803 |
| **A: `probes`** | **0.180** | **0.216** |
| B: `screengi` | 0.354 | 0.282 |

Top left: no bounced light. Top right: A. Bottom left: B. Bottom right: path traced.

After 3 seconds:

![The room after 3 seconds, with each method](images/room-3.jpg)

After 8 seconds:

![The room after 8 seconds, with each method](images/room-8.jpg)

- **A** is close everywhere, and slightly too dark: by about 7% on average. It knows nothing smaller than the space
  between two probes, about half a meter here, so ambient occlusion adds the small shadows.
- **B** changes with the view. It is about a third too dark after 3 seconds and a fifth too bright in red after 8,
  because it can only use light from what is in the picture. Where it finds nothing it guesses the picture's average.

## Which one to keep

**Keep A, the probes, unless the M1 Max shows that it is too slow.** It is the closer one at both moments,
and its light doesn't depend on where the camera looks. This rests on the pictures alone. B stays behind the
same interface until the times are known, and should then be removed if A meets the target.

## Known limits

- Bounced light and lamp shadows are in no preset yet, because their cost is unknown. `--demo` switches them on.
- Only the two strongest lamps cast shadows.
- Shiny things show the average light around them, not a reflection.
- Rays ignore objects with holes, such as leaves, and see each object in the average color of its image.
- In a scene larger than about 24 m, or 12 m high (16 m and 8 m once something has moved out of it), probes are 1.5 m apart and follow the camera. Thin walls may
  leak light there.
- With B, the light of a lamp that is deleted fades over about 24 frames.
- Room for the lists of visible objects grew with the lamp shadows. On a graphics card that only allows
  buffers of 128 MiB, the limit is now about 175,000 objects with six levels of detail.
- No new `unsafe` was written, and what was there calls graphics drivers, which Miri can't run.

## The next three tasks

1. **Measure both methods on the M1 Max**, keep one, and put it and lamp shadows into the presets.
2. **Spread the probes' work over several frames, and place fewer of them in empty space.** It is the simplest
   way to make A cheaper, and it allows larger scenes.
3. **Reflections that fall back to the probes**, so that metal looks right in rooms.
