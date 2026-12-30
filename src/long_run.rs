//! Pictures of a scene, and runs that time every single frame for minutes.
//!
//! `--bench` compares averages between techniques. A long run looks for the one slow frame.

use std::{
    error::Error,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use glam::UVec2;

use crate::{
    frame_timer::{FrameTimer, FrameTimes},
    gfx,
    gpu::Gpu,
    picture::{self, Canvas},
    profiler::Profiler,
    reference::Reference,
    renderer::{Frame, Renderer},
    scene_file,
    settings::Settings,
    simulation::Simulation,
};

/// Frames before counting starts, for techniques that build on earlier frames.
const WARM_UP: u32 = 120;
/// The longest that a frame may take for 60 frames in a second.
const LIMIT: f64 = 1000.0 / 60.0;

/// A world, the renderer that draws it, and what it is drawn to.
struct Stage {
    gpu: Gpu,
    renderer: Renderer,
    simulation: Simulation,
    canvas: Canvas,
}

impl Stage {
    fn new(scene: &str, size: UVec2, trace_rays: bool) -> Result<Self, Box<dyn Error>> {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, trace_rays));
        let scene = scene_file::load(&gpu, scene)?;
        Ok(Self {
            simulation: Simulation::new(&scene, 0.0),
            renderer: Renderer::new(&gpu, scene, picture::FORMAT, size),
            canvas: Canvas::new(&gpu, size),
            gpu,
        })
    }

    fn frame(&self, time: f32, settings: Settings) -> Frame {
        Frame {
            camera: (self.renderer.scene.path)(time),
            time,
            settings,
            grid: false,
        }
    }
}

/// What to take a picture of.
pub struct Shot<'a> {
    pub scene: &'a str,
    pub size: UVec2,
    /// In seconds since the scene started.
    pub time: f32,
    /// With this many paths of light for each pixel, instead of the usual techniques.
    pub path_traced: Option<u32>,
}

/// Saves a picture of a scene.
pub fn screenshot(shot: &Shot, settings: Settings, file: &Path) -> Result<(), Box<dyn Error>> {
    let mut stage = Stage::new(shot.scene, shot.size, shot.path_traced.is_some())?;
    if let Some(samples) = shot.path_traced {
        let frame = stage.frame(shot.time, settings);
        stage.simulation.update(shot.time);
        let snapshot = stage.simulation.snapshot();
        let (gpu, renderer) = (&stage.gpu, &mut stage.renderer);
        let mut reference = Reference::new(gpu, renderer)?;
        reference.draw(gpu, renderer, &stage.canvas.view, &frame, snapshot, samples)?;
    } else {
        // The frames before it, for techniques that build on them.
        for number in (0..=WARM_UP).rev() {
            let time = shot.time - number as f32 / 60.0;
            let frame = stage.frame(time, settings);
            stage.simulation.update(time);
            let snapshot = stage.simulation.snapshot();
            (stage.renderer).draw(&stage.canvas.view, &frame, snapshot, None);
            (stage.gpu.device).poll(wgpu::PollType::wait_indefinitely())?;
        }
    }
    stage.canvas.read(&stage.gpu)?.save(file)?;
    println!("Saved {}", file.display());
    Ok(())
}

/// What to run.
pub struct Options<'a> {
    pub scene: &'a str,
    pub settings: &'a [String],
    pub size: UVec2,
    pub length: Duration,
    pub dir: PathBuf,
}

/// The times of a run, in milliseconds.
#[derive(Debug, PartialEq)]
struct Summary {
    average: f64,
    /// The average of the slowest 1% of frames.
    slowest: f64,
    worst: f64,
}

impl Summary {
    fn new(times: impl Iterator<Item = f64>) -> Option<Self> {
        let mut times: Vec<_> = times.collect();
        times.sort_by(|a, b| b.total_cmp(a));
        let average = |times: &[f64]| times.iter().sum::<f64>() / times.len() as f64;
        Some(Self {
            worst: *times.first()?,
            slowest: average(&times[..times.len().div_ceil(100)]),
            average: average(&times),
        })
    }
}

impl std::fmt::Display for Summary {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(
            f,
            "{:.2} | {:.2} | {:.2}",
            self.average, self.slowest, self.worst
        )
    }
}

fn row(summary: Option<Summary>) -> String {
    summary.map_or("unknown | unknown | unknown".into(), |times| {
        times.to_string()
    })
}

/// Draws one set of techniques after the other for a while, and writes every frame's time to a
/// file for each, a picture at the end, and `report.md`.
pub fn run(options: &Options) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(&options.dir)?;
    let mut report = String::new();
    for text in options.settings {
        let settings = Settings::parse(text)?;
        // A new device for each, so that memory can be compared.
        let mut stage = Stage::new(options.scene, options.size, false)?;
        if report.is_empty() {
            write!(
                report,
                "# A long run of {}\n\n{}\n",
                options.scene,
                stage.gpu.report()
            )?;
            if stage.gpu.is_software() {
                report +=
                    "**Not a valid measurement:** the processor stood in for a graphics card.\n\n";
            }
            if cfg!(debug_assertions) {
                report +=
                    "**Not a valid measurement:** this is a debug build. Use `--release`.\n\n";
            }
            let (size, length) = (options.size, options.length);
            write!(
                report,
                "{}x{}, {length:.0?} for each, after {WARM_UP} frames that are not counted. Times are \
                 in milliseconds. A frame lasts from the start of its game logic until the graphics \
                 card is done with it, and the next one starts then.\n\n\
                 | Techniques | Frames | Frame average | Slowest 1% | Worst | Over {LIMIT:.1} | \
                 CPU average | Slowest 1% | Worst | GPU average | Slowest 1% | Worst | GPU memory | \
                 Pipelines made during the run |\n\
                 |---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n",
                size.x, size.y,
            )?;
        }
        let csv = options.dir.join(format!("{text}.csv"));
        let pipelines = gfx::pipelines_made(&stage.gpu.device);
        for number in 0..WARM_UP {
            draw(&mut stage, number, settings, None)?;
        }
        let mut timer = FrameTimer::new(&stage.gpu, Some(&csv), true)?;
        let start = Instant::now();
        let mut number = WARM_UP;
        while start.elapsed() < options.length {
            draw(&mut stage, number, settings, Some(&mut timer))?;
            number += 1;
        }
        let end = start.elapsed().as_secs_f64();
        let frames = timer.finish(&stage.gpu);
        let made = gfx::pipelines_made(&stage.gpu.device) - pipelines;
        let lengths = lengths(&frames, end);
        let late = lengths.iter().filter(|length| **length > LIMIT).count();
        let memory = stage
            .gpu
            .allocated_memory()
            .map_or("unknown".into(), |bytes| {
                format!("{:.0} MiB", bytes as f64 / (1024.0 * 1024.0))
            });
        writeln!(
            report,
            "| `{text}` | {} | {} | {late} | {} | {} | {memory} | {made} |",
            frames.len(),
            row(Summary::new(lengths.into_iter())),
            row(Summary::new(frames.iter().map(|frame| frame.cpu))),
            row(Summary::new(frames.iter().filter_map(|frame| frame.gpu))),
        )?;
        let picture = options.dir.join(format!("{text}.png"));
        stage.canvas.read(&stage.gpu)?.save(&picture)?;
    }
    fs::write(options.dir.join("report.md"), &report)?;
    println!("{report}\nSaved in {}", options.dir.display());
    Ok(())
}

/// How long each frame lasted, when the last one ended `end` seconds after the first one started.
fn lengths(frames: &[FrameTimes], end: f64) -> Vec<f64> {
    let starts = frames.iter().map(|frame| frame.start);
    let ends = starts.clone().skip(1).chain([end]);
    (starts.zip(ends))
        .map(|(start, end)| (end - start) * 1000.0)
        .collect()
}

fn draw(
    stage: &mut Stage,
    number: u32,
    settings: Settings,
    timer: Option<&mut FrameTimer>,
) -> Result<(), Box<dyn Error>> {
    let start = Instant::now();
    // 60 frames are always one second for the scene, however long they really take.
    let frame = stage.frame(number as f32 / 60.0, settings);
    stage.simulation.update(frame.time);
    let gpu = stage.gpu.clone();
    let mut draw = |profiler: Option<&mut Profiler>| {
        let snapshot = stage.simulation.snapshot();
        (stage.renderer).draw(&stage.canvas.view, &frame, snapshot, profiler);
        let submitted = Instant::now();
        let done = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        (done, submitted.elapsed().as_secs_f64() * 1000.0)
    };
    let mut done = Ok(wgpu::PollStatus::QueueEmpty);
    match timer {
        Some(timer) => timer.frame(&gpu, start, |profiler| {
            let waited;
            (done, waited) = draw(profiler);
            waited
        }),
        None => (done, _) = draw(None),
    }
    done?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slowest_frames_are_not_hidden() {
        let times = (1..=200).map(f64::from);
        let expected = Summary {
            average: 100.5,
            slowest: 199.5,
            worst: 200.0,
        };
        assert_eq!(Summary::new(times), Some(expected));
        assert_eq!(Summary::new([].into_iter()), None);
    }

    #[test]
    fn a_frame_lasts_until_the_next_one() {
        let frame = |start| FrameTimes {
            number: 0,
            start,
            interval: None,
            cpu: 0.0,
            gpu: None,
            passes: Vec::new(),
        };
        let lengths = lengths(&[frame(0.0), frame(0.25)], 0.75);
        assert_eq!(lengths, [250.0, 500.0]);
    }

    /// The room with only the light of its lamp, and what `more` adds, for a few frames.
    fn room(more: &str) -> Vec<picture::Picture> {
        let mut stage = Stage::new("room", UVec2::new(160, 90), false).unwrap();
        let device = stage.gpu.device.clone();
        let pipelines = gfx::pipelines_made(&device);
        let settings = Settings::parse(&format!("none+lights{more}")).unwrap();
        let pictures = (0..60).map(|number| {
            draw(&mut stage, number, settings, None).unwrap();
            stage.canvas.read(&stage.gpu).unwrap()
        });
        let pictures = pictures.collect();
        // Another scene needs a renderer of its own, but nothing new has to be compiled.
        let scene = scene_file::load(&stage.gpu, "indoor").unwrap();
        Renderer::new(&stage.gpu, scene, picture::FORMAT, UVec2::ONE);
        assert_eq!(gfx::pipelines_made(&device), pipelines, "{more}");
        pictures
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn walls_tint_what_is_near_them() {
        // How much redder the back wall is next to the red wall than next to the green one.
        let tint = |pictures: &[picture::Picture]| {
            let last = pictures.last().unwrap();
            let [red, green] = [[0.28, 0.33], [0.71, 0.76]].map(|x| last.average(x, [0.22, 0.32]));
            (red.x / red.y) / (green.x / green.y)
        };
        let plain = tint(&room(""));
        for method in ["+probes", "+screengi"] {
            let pictures = room(method);
            let tint = tint(&pictures);
            assert!(tint > plain * 1.05, "{method} {tint}, without it {plain}");
            // The lamp moves all the time, but the light it gives must not jump.
            let floor = |picture: &picture::Picture| {
                (picture.average([0.35, 0.5], [0.85, 0.95])).element_sum()
            };
            for frames in pictures[30..].windows(2) {
                let change = floor(&frames[1]) / floor(&frames[0]);
                assert!((change - 1.0).abs() < 0.02, "{method} {change}");
            }
        }
    }
}
