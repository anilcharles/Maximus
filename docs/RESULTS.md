# Results of milestone 1

Measured on 30 December 2026 on an M1 Max with 32 GPU cores (macOS 27.4, on the charger, High Power), at
commit `6ffb9d7`. The pictures were compared on Linux with a software graphics card.

**Both kinds of bounced light run at about 130 frames per second. Two targets were missed:** a few frames took
longer than 16.6 ms, and a small change takes 9.5 s to run instead of 2 s.

## Targets

| Target | Result |
|---|---|
| No frame over 16.6 ms in 10 minutes | **Missed by both.** A: 12 of 78,274 frames, the worst 40.0 ms. B: 3 of 79,268, the worst 23.6 ms |
| Bounced light reacts smoothly when the light moves | In a test at 160×90, the floor's brightness changes by less than 2% from one frame to the next, with both methods. Nobody has judged it by eye on a real screen yet |
| A red wall visibly tints nearby objects | Yes, with both methods. See the pictures, and the test `walls_tint_what_is_near_them` |
| A small change to the code runs in under 2 s | **Missed.** 9.5 to 9.9 s in a release build, 8.6 s in a debug build |
| Nothing is compiled while playing | None of the engine's own pipelines in any run. What MetalFX does inside is Apple's and can't be counted |

**The slow frames.** All 12 of A came between 135 and 153 s, in bursts about 2.5 s apart. In the ten worst, the
graphics card's time for the frame was normal. Something else on the Mac may have caused them: a virtual machine used about
half a processor core, Firefox was open, and the Mac had started 10 minutes before. That is a guess. A second
run on a quiet Mac has to show it.

**The slow rebuild.** In a release build, compiling takes about 8.8 s and starting 0.7 s. The engine is one
crate, so most of it is compiled again after every change. A debug build compiles in 1.6 s, but then takes 7 s to
show its first frame.

## Speed and memory

The room at 1920×1080 for 10 minutes each, in ms, without a window. The preset `high` draws at 67% of that,
1286×723, and MetalFX makes it larger. **Drawing at the full 1920×1080 was not measured.**

| Method | Frame average | Slowest 1% | Worst | GPU average | GPU slowest 1% | GPU worst | CPU average | GPU memory |
|---|---|---|---|---|---|---|---|---|
| A: `probes` | 7.67 | 9.38 | 40.02 | 6.50 | 7.52 | 19.82 | 0.75 | 291 MiB |
| B: `screengi` | 7.57 | 9.75 | 23.59 | 6.41 | 8.41 | 9.43 | 0.75 | 295 MiB |

What each step adds, from 30 seconds each:

| Techniques | GPU average | GPU slowest 1% | GPU memory |
|---|---|---|---|
| `high` | 3.06 | 4.05 | 224 MiB |
| `high+lampshadows` | 4.09 | 5.09 | 275 MiB |
| `high+lampshadows+probes` | 6.42 | 7.23 | 296 MiB |
| `high+lampshadows+screengi` | 6.42 | 8.44 | 300 MiB |

So either kind of bounced light costs about 2.3 ms on the graphics card, and shadows for lamps about 1 ms.

**In a window** with method A, run twice for a minute, leaving out the first 2 seconds. One run held 120 frames
per second, with no frame over 9.7 ms. In the other, 1,383 of 3,881 frames took longer than 16.6 ms, and one took
1.47 s. Half of its frames drew nothing, which happens when the window is hidden, but nobody was using the Mac. The cause is not known.

To repeat it, on the Mac, plugged in and with other apps closed:

```sh
cargo run --release -- --long-run 600                      # both methods, 10 minutes each
cargo run --release -- --demo --frame-log target/demo.csv  # with the window and the screen
```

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

**Keep A, the probes.** Both cost the same on the M1 Max, and A is closer to the path-traced picture at both
moments. Its light doesn't depend on where the camera looks, and its slowest 1% on the graphics card is lower. A had more
slow frames, 12 against 3, but nothing so far links them to the method. If a second run does, this has to be decided
again. B can be removed once that is known.

## Known limits

- Bounced light and lamp shadows are in no preset yet, because the presets have to be measured again with them. `--demo` switches them on.
- Only the two strongest lamps cast shadows.
- Shiny things show the average light around them, not a reflection.
- Rays ignore objects with holes, such as leaves, and see each object in the average color of its image.
- In a scene larger than about 24 m, or 12 m high (16 m and 8 m once something has moved out of it), probes are 1.5 m apart and follow the camera. Thin walls may
  leak light there.
- With B, the light of a lamp that is deleted fades over about 24 frames.
- Room for the lists of visible objects grew with the lamp shadows. On a graphics card that only allows
  buffers of 128 MiB, the limit is now about 175,000 objects with six levels of detail.
- No new `unsafe` was written, and what was there calls graphics drivers, which Miri can't run.
- On the Mac, 3 of the 12 graphics tests failed at `6ffb9d7`, because the first picture of a new renderer was black with
  MetalFX. Two of them failed the same way before this milestone. A fix is written, but not tried on a Mac yet.

## The next three tasks

1. **Find the slow frames.** Run A again on a quiet Mac, at 67% and at 100%, and look into the hitch in the window. Then put
   the probes and lamp shadows into the presets.
2. **Make small changes show up faster**, by splitting the engine into several crates and reloading shaders
   while it runs.
3. **Reflections that fall back to the probes**, so that metal looks right in rooms.
