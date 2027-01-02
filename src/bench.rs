//! Measures how long frames take and how good they look, the same way every time.
//!
//! Each frame is drawn to a texture instead of a window, so the screen's refresh rate has no
//! effect. The camera path and the scene depend only on the frame number. A frame starts when
//! the graphics card has finished the one before it, so that their times never overlap. That
//! also means that a very light scene may run the graphics card below its full clock speed.
//!
//! Frames per second are measured apart from that, with the next frame prepared while the graphics
//! card still draws, as the window does it. Pictures that DLSS makes up count there too.

use std::{
    collections::VecDeque,
    error::Error,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

use glam::{Quat, UVec2, uvec2};

use crate::{
    animation::Moves,
    camera::Camera,
    document::{Document, Library, Shape},
    gpu::Gpu,
    picture::{self, Canvas, Picture},
    profiler::{PassTime, Profiler},
    project_file,
    reference::Reference,
    renderer::{Frame, Renderer},
    scenes,
    settings::Settings,
    texture_cache::TextureCache,
};

/// How large pictures are, unless `--size` says something else.
pub const SIZE: UVec2 = uvec2(2560, 1440);
const RUNS: usize = 3;
/// Other programs can only make a run slower. So runs are repeated, up to this many times,
/// until `RUNS` of them agree.
const MOST_RUNS: usize = 10;
/// How far the averages of runs that agree may be apart: a fraction, or this many milliseconds.
const AGREEMENT: (f64, f64) = (0.05, 0.05);
/// Frames before measuring starts, and frames measured, in each run.
const LENGTH: (u32, u32) = (120, 600);
/// Shorter runs, to choose between options. Not for final results.
const QUICK_LENGTH: (u32, u32) = (30, 120);
/// Without a graphics card the times mean nothing, so only show that it works.
const SOFTWARE_LENGTH: (u32, u32) = (2, 20);
/// The frames that are compared with the reference.
const PICTURE_FRAMES: [u32; 3] = [90, 270, 450];
/// Frames drawn before each picture, for techniques that build on earlier frames.
const LEAD_IN: u32 = 60;
/// The same without a graphics card, which takes seconds for each.
const SOFTWARE_LEAD_IN: u32 = 3;
/// How many frames can be on their way while the frames per second are counted.
const IN_FLIGHT: usize = 2;
const REFERENCE_DIR: &str = "target/reference";

/// The average and 99th percentile of a set of times, in milliseconds.
#[derive(Debug, PartialEq)]
struct Stats {
    average: f64,
    p99: f64,
}

impl Stats {
    /// `None` if there is nothing to summarize.
    fn new(mut times: Vec<f64>) -> Option<Self> {
        times.sort_by(f64::total_cmp);
        // Nearest rank: the smallest time that at least 99% of frames don't exceed.
        let rank = (times.len() * 99).div_ceil(100);
        Some(Self {
            p99: *times.get(rank.checked_sub(1)?)?,
            average: times.iter().sum::<f64>() / times.len() as f64,
        })
    }
}

/// What to measure.
pub struct Options {
    pub dir: PathBuf,
    pub scenes: Vec<String>,
    /// Sets of techniques, as written on the command line.
    pub settings: Vec<String>,
    /// Only draw the pictures and compare them, which takes much less time.
    pub pictures_only: bool,
    /// Short runs and one picture for each scene.
    pub quick: bool,
    pub size: UVec2,
}

/// The frame at a place on the scene's path. 60 frames are always one second.
fn frame(renderer: &Renderer, number: u32, settings: Settings) -> Frame {
    let time = number as f32 / 60.0;
    Frame {
        camera: (renderer.scene.path)(time),
        time,
        settings,
        grid: false,
    }
}

fn reference_path(scene: &str, number: u32) -> PathBuf {
    Path::new(REFERENCE_DIR).join(format!("{scene}-{number}.png"))
}

fn renderer(gpu: &Gpu, scene: &str, size: UVec2) -> Result<Renderer, Box<dyn Error>> {
    let scene = scenes::by_name(scene).ok_or_else(|| format!("unknown scene: {scene:?}"))?;
    Ok(Renderer::new(gpu, scene, picture::FORMAT, size))
}

/// Opens a saved scene. Also returns the camera that it was saved with.
fn open(
    gpu: &Gpu,
    file: &Path,
    moves: Moves,
    size: UVec2,
) -> Result<(Renderer, Camera), Box<dyn Error>> {
    let document = Document::open(file)?;
    let mut library = Library::new();
    library.largest_buffer = gpu.largest_buffer();
    library.cache = TextureCache::of_this_computer();
    if let Some(error) = library.load_all(&document).into_iter().next() {
        return Err(error.into());
    }
    let scene = library.scene(&document, moves);
    let start = match document.view {
        Some(view) => view.camera(),
        None => (scene.path)(0.0),
    };
    let mut renderer = Renderer::new(gpu, scene, picture::FORMAT, size);
    // As in the window.
    renderer.bends_in_turns = true;
    Ok((renderer, start))
}

/// The camera in a saved scene: it starts at `start`, looks around and walks a little.
fn wander(start: &Camera, time: f32) -> Camera {
    let turn = Quat::from_rotation_y((time * 0.6).sin() * 0.4);
    let position = start.position + start.forward().with_y(0.0) * (time * 0.4).sin();
    Camera::new(position, position + turn * start.forward())
}

/// The times of one run.
struct Run {
    cpu: Stats,
    /// `None` without GPU timers.
    gpu: Option<Stats>,
    /// The average time of each pass. Passes can overlap.
    passes: Vec<(&'static str, f64)>,
    /// How many frames are drawn in a second, and how many are shown.
    rates: [f64; 2],
}

impl Run {
    /// What runs are compared by.
    fn average(&self) -> f64 {
        self.gpu.as_ref().unwrap_or(&self.cpu).average
    }
}

/// True if the fastest `RUNS` runs agree. Expects the fastest run first.
fn steady(averages: &[f64]) -> bool {
    let (fraction, least) = AGREEMENT;
    averages.len() >= RUNS
        && averages[RUNS - 1] - averages[0] <= (averages[0] * fraction).max(least)
}

struct Bench<'a> {
    gpu: &'a Gpu,
    /// What pictures are named after.
    name: String,
    renderer: Renderer,
    /// Where the camera of a saved scene starts.
    start: Option<Camera>,
    canvas: Canvas,
    profiler: Option<Profiler>,
}

impl Bench<'_> {
    fn frame(&self, number: u32, settings: Settings) -> Frame {
        let mut frame = frame(&self.renderer, number, settings);
        if let Some(start) = &self.start {
            frame.camera = wander(start, frame.time);
        }
        frame
    }

    /// Draws a frame and waits for it. Returns the processor time it took, in milliseconds.
    fn draw(&mut self, frame: &Frame, timed: bool) -> Result<f64, Box<dyn Error>> {
        let start = Instant::now();
        let profiler = self.profiler.as_mut().filter(|_| timed);
        self.renderer.stream(frame.settings.has("streaming"));
        self.renderer.draw(&self.canvas.view, frame, profiler);
        let cpu_time = start.elapsed().as_secs_f64() * 1000.0;
        self.make_up(frame.settings)?;
        self.gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        Ok(cpu_time)
    }

    /// Lets DLSS make up the pictures before the one that was drawn last, if it should. Returns how
    /// many pictures there are now.
    fn make_up(&mut self, settings: Settings) -> Result<u32, Box<dyn Error>> {
        let shown = self.renderer.shown_for_each(settings);
        for index in 1..shown {
            let made_up = (self.renderer).make_up(&self.canvas.view, index, shown - 1);
            made_up.ok_or("DLSS could not make up a picture")?;
        }
        Ok(shown)
    }

    /// How many frames are drawn in a second, and how many are shown.
    fn rates(&mut self, settings: Settings, frames: u32) -> Result<[f64; 2], Box<dyn Error>> {
        let mut waiting = VecDeque::new();
        let mut shown = 0;
        let start = Instant::now();
        for number in 0..frames {
            let frame = self.frame(number, settings);
            self.renderer.stream(settings.has("streaming"));
            self.renderer.draw(&self.canvas.view, &frame, None);
            shown += self.make_up(settings)?;
            // Only marks how far the graphics card is.
            let encoder = self.gpu.device.create_command_encoder(&Default::default());
            waiting.push_back(self.gpu.queue.submit([encoder.finish()]));
            if waiting.len() > IN_FLIGHT {
                self.gpu.device.poll(wgpu::PollType::Wait {
                    submission_index: waiting.pop_front().flatten(),
                    timeout: None,
                })?;
            }
        }
        self.gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        let seconds = start.elapsed().as_secs_f64();
        Ok([frames, shown].map(|count| f64::from(count) / seconds))
    }

    fn run(
        &mut self,
        settings: Settings,
        (warm_up, frames): (u32, u32),
    ) -> Result<Run, Box<dyn Error>> {
        for number in 0..warm_up {
            self.draw(&self.frame(number, settings), false)?;
        }
        let cpu = (0..frames)
            .map(|number| self.draw(&self.frame(number, settings), true))
            .collect::<Result<_, _>>()?;
        let rates = self.rates(settings, if self.gpu.is_software() { 4 } else { frames })?;
        let frames = match &mut self.profiler {
            Some(profiler) => profiler.read(self.gpu)?,
            None => Vec::new(),
        };
        Ok(Run {
            rates,
            cpu: Stats::new(cpu).ok_or("no frames were measured")?,
            gpu: Stats::new(frames.iter().map(|passes| frame_time(passes)).collect()),
            passes: average_passes(&frames),
        })
    }

    /// Draws the frames that have a reference, and returns how far they are from it.
    fn pictures(
        &mut self,
        dir: &Path,
        name: &str,
        settings: Settings,
        frames: &[u32],
    ) -> Result<Vec<f32>, Box<dyn Error>> {
        let lead_in = match self.gpu.is_software() {
            true => SOFTWARE_LEAD_IN,
            false => LEAD_IN,
        };
        let mut scores = Vec::new();
        // They should be as right as the techniques allow.
        let turns = std::mem::replace(&mut self.renderer.bends_in_turns, false);
        for &number in frames {
            for number in number - lead_in..=number {
                self.draw(&self.frame(number, settings), false)?;
            }
            let picture = self.canvas.read(self.gpu)?;
            let scene = &self.name;
            picture.save(&dir.join(format!("{scene}-{number}-{name}.png")))?;
            let size = self.renderer.output_size();
            let between = self.renderer.shown_for_each(settings) - 1;
            if let Some(made_up) = (between > 0)
                .then(|| (self.renderer).make_up(&self.canvas.view, between, between))
                .flatten()
            {
                let made_up = Picture::read(self.gpu, made_up.texture(), UVec2::ZERO, size)?;
                made_up.save(&dir.join(format!("{scene}-{number}-{name}-made-up.png")))?;
            }
            let reference = reference_path(scene, number);
            if let Some((score, map)) = compare(&picture, &reference)? {
                map.save(&dir.join(format!("{scene}-{number}-{name}-difference.png")))?;
                scores.push(score);
            }
        }
        self.renderer.bends_in_turns = turns;
        Ok(scores)
    }
}

/// From the start of the first pass to the end of the last.
fn frame_time(passes: &[PassTime]) -> f64 {
    passes.iter().map(|pass| pass.end).fold(0.0, f64::max)
}

fn average_passes(frames: &[Vec<PassTime>]) -> Vec<(&'static str, f64)> {
    let mut totals: Vec<(&'static str, f64)> = Vec::new();
    for pass in frames.iter().flatten() {
        let time = pass.end - pass.start;
        match totals.iter_mut().find(|(name, _)| *name == pass.name) {
            Some((_, total)) => *total += time,
            None => totals.push((pass.name, time)),
        }
    }
    for (_, total) in &mut totals {
        *total /= frames.len() as f64;
    }
    totals
}

#[cfg(feature = "flip")]
fn compare(picture: &Picture, reference: &Path) -> Result<Option<(f32, Picture)>, Box<dyn Error>> {
    if !reference.exists() {
        return Ok(None);
    }
    picture.flip(&Picture::load(reference)?).map(Some)
}

#[cfg(not(feature = "flip"))]
fn compare(_: &Picture, _: &Path) -> Result<Option<(f32, Picture)>, Box<dyn Error>> {
    Ok(None)
}

/// The middle of the averages with the lowest and highest, then the middle of the 99%.
fn summary(mut stats: Vec<&Stats>) -> String {
    if stats.is_empty() {
        return "not measured | not measured".into();
    }
    let middle = stats.len() / 2;
    stats.sort_by(|a, b| a.p99.total_cmp(&b.p99));
    let p99 = stats[middle].p99;
    stats.sort_by(|a, b| a.average.total_cmp(&b.average));
    let (low, high) = (stats[0].average, stats[stats.len() - 1].average);
    format!(
        "{:.2} ({low:.2}–{high:.2}) | {p99:.2}",
        stats[middle].average
    )
}

/// Measures every configuration until its runs agree, and returns the fastest `RUNS` of each.
fn measure(
    bench: &mut Bench,
    configurations: &[(&str, Settings)],
    length: (u32, u32),
) -> Result<Vec<Vec<Run>>, Box<dyn Error>> {
    let mut results: Vec<Vec<Run>> = configurations.iter().map(|_| Vec::new()).collect();
    for _ in 0..MOST_RUNS {
        // Taking turns, so that a warmer computer slows all configurations equally.
        for ((_, settings), runs) in configurations.iter().zip(&mut results) {
            let averages: Vec<_> = runs.iter().map(Run::average).collect();
            if !steady(&averages) {
                runs.push(bench.run(*settings, length)?);
                runs.sort_by(|a, b| a.average().total_cmp(&b.average()));
            }
        }
    }
    for runs in &mut results {
        runs.truncate(RUNS);
    }
    Ok(results)
}

/// Runs the benchmark, and writes `report.md` and pictures to a directory.
pub fn run(options: &Options) -> Result<(), Box<dyn Error>> {
    let configurations = options
        .settings
        .iter()
        .map(|text| Ok((text.as_str(), Settings::parse(text)?)))
        .collect::<Result<Vec<_>, String>>()?;
    fs::create_dir_all(&options.dir)?;
    // wgpu calls ray queries experimental, so what doesn't need them is measured without.
    let trace_rays = configurations
        .iter()
        .any(|(_, settings)| settings.has("gi") || settings.has("manylights"));
    let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, trace_rays));
    let length = if gpu.is_software() {
        SOFTWARE_LENGTH
    } else if options.quick {
        QUICK_LENGTH
    } else {
        LENGTH
    };
    let pictures = if options.quick {
        &PICTURE_FRAMES[1..2]
    } else {
        &PICTURE_FRAMES[..]
    };
    let mut report = format!("# Benchmark\n\n{}\n", gpu.report());
    if gpu.is_software() {
        report += "**Not a valid measurement:** the processor stood in for a graphics card.\n\n";
    }
    if options.quick {
        report += "**A quick look:** short runs and one picture. Not for final results.\n\n";
    }
    if cfg!(debug_assertions) {
        report += "**Not a valid measurement:** this is a debug build. Use `--release`.\n\n";
    }
    write!(
        report,
        "{}x{}. Runs of {} frames after {} warm-up frames, repeated until {RUNS} agree. Results\n\
         marked as unsteady never did. Times are in milliseconds: the middle run, with the\n\
         lowest and highest average in brackets. FLIP is the difference from the path-traced\n\
         reference, where 0 is the same. Frames a second are counted with the next frame prepared\n\
         while the last is drawn, without a screen. Those shown include made-up ones.\n",
        options.size.x, options.size.y, length.1, length.0
    )?;
    for name in &options.scenes {
        // One that comes with the engine, or a file.
        let (renderer, start, name) = if project_file::is_project(name.as_ref()) {
            let file = Path::new(name);
            let (renderer, start) = open(&gpu, file, Moves::Game, options.size)?;
            // Never the name of an example, whose reference it would be compared with.
            (renderer, Some(start), name.replace(['/', '\\', ':'], "-"))
        } else {
            let renderer = renderer(&gpu, name, options.size)?;
            let name = renderer.scene.name.to_string();
            (renderer, None, name)
        };
        let mut bench = Bench {
            name: name.clone(),
            renderer,
            start,
            canvas: Canvas::new(&gpu, options.size),
            profiler: Profiler::new(&gpu, length.1),
            gpu: &gpu,
        };
        let scene = &bench.renderer.scene;
        write!(
            report,
            "\n## {name}\n\n{} objects, {:.1} million triangles, {} lamps\n\n\
             | Techniques | FLIP | GPU average | GPU 99% | CPU average | CPU 99% | Drawn a second | Shown a second |\n\
             |---|---|---|---|---|---|---|---|\n",
            scene.objects.len(),
            scene.triangles() as f64 / 1.0e6,
            scene.lights.len(),
        )?;
        let results = if options.pictures_only {
            configurations.iter().map(|_| Vec::new()).collect()
        } else {
            measure(&mut bench, &configurations, length)?
        };
        let mut passes = String::new();
        for ((text, settings), runs) in configurations.iter().zip(results) {
            let scores = bench.pictures(&options.dir, text, *settings, pictures)?;
            let score = if scores.is_empty() {
                "no reference".into()
            } else {
                format!("{:.4}", scores.iter().sum::<f32>() / scores.len() as f32)
            };
            let gpu = summary(runs.iter().filter_map(|run| run.gpu.as_ref()).collect());
            let cpu = summary(runs.iter().map(|run| &run.cpu).collect());
            let averages: Vec<_> = runs.iter().map(Run::average).collect();
            let note = if runs.is_empty() || steady(&averages) {
                ""
            } else {
                " **unsteady**"
            };
            let rates = match runs.get(runs.len() / 2) {
                Some(run) => format!("{:.0} | {:.0}", run.rates[0], run.rates[1]),
                None => "not measured | not measured".into(),
            };
            writeln!(
                report,
                "| `{text}`{note} | {score} | {gpu} | {cpu} | {rates} |"
            )?;
            if let Some(run) = runs.first().filter(|run| !run.passes.is_empty()) {
                let list: Vec<_> = run
                    .passes
                    .iter()
                    .map(|(name, time)| format!("{name} {time:.2}"))
                    .collect();
                writeln!(passes, "- `{text}`: {}", list.join(", "))?;
            }
        }
        let memory = match gpu.allocated_memory() {
            Some(bytes) => format!("{:.0} MiB", bytes as f64 / (1024.0 * 1024.0)),
            None => "not measured (the graphics API doesn't report it)".into(),
        };
        write!(report, "\nGPU memory with everything loaded: {memory}\n")?;
        if !passes.is_empty() {
            write!(report, "\nEach pass, which can overlap:\n\n{passes}")?;
        }
    }
    fs::write(options.dir.join("report.md"), &report)?;
    println!("{report}\nSaved in {}", options.dir.display());
    Ok(())
}

/// Draws a path-traced picture of a saved scene: what one of its cameras sees, or what the editor shows
/// when it opens it.
pub fn picture_of(
    gpu: &Gpu,
    file: &Path,
    camera: Option<&str>,
    settings: Settings,
    samples: u32,
    mut size: UVec2,
) -> Result<(), Box<dyn Error>> {
    let taker = camera.map(|name| {
        let mut objects = Document::open(file)?.objects.into_iter();
        let found = objects.find(|object| object.shape == Shape::Camera && object.name == name);
        found.ok_or(format!("The scene has no camera named {name:?}"))
    });
    let taker = taker.transpose()?;
    if let Some(taker) = &taker {
        // As in the Render Queue.
        size.y = taker.picture_height(size.x);
    }
    let (mut renderer, view) = open(gpu, file, Moves::Nothing, size)?;
    let view = taker.map_or(view, |taker| taker.as_picture());
    let mut reference = Reference::new(gpu, &renderer)?;
    let canvas = Canvas::new(gpu, size);
    let start = Instant::now();
    let frame = Frame {
        camera: view,
        ..frame(&renderer, 0, settings)
    };
    reference.draw(gpu, &mut renderer, &canvas.view, &frame, samples)?;
    let mut name = file
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    if let Some(camera) = camera {
        name += "_";
        name.extend(
            camera
                .chars()
                .map(|c| if c.is_alphanumeric() { c } else { '-' }),
        );
    }
    let path = Path::new(REFERENCE_DIR).join(format!("{name}.png"));
    canvas.read(gpu)?.save(&path)?;
    println!("{} ({:.0?})", path.display(), start.elapsed());
    Ok(())
}

/// Draws the reference pictures.
pub fn make_references(
    gpu: &Gpu,
    scenes: &[String],
    settings: Settings,
    samples: u32,
    size: UVec2,
) -> Result<(), Box<dyn Error>> {
    for name in scenes {
        let mut renderer = renderer(gpu, name, size)?;
        let mut reference = Reference::new(gpu, &renderer)?;
        let canvas = Canvas::new(gpu, size);
        for number in PICTURE_FRAMES {
            let start = Instant::now();
            let frame = frame(&renderer, number, settings);
            reference.draw(gpu, &mut renderer, &canvas.view, &frame, samples)?;
            let path = reference_path(name, number);
            canvas.read(gpu)?.save(&path)?;
            println!("{} ({:.0?})", path.display(), start.elapsed());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_use_the_nearest_rank() {
        let times = (1..=200).rev().map(f64::from).collect();
        let expected = Stats {
            average: 100.5,
            p99: 198.0,
        };
        assert_eq!(Stats::new(times), Some(expected));
    }

    #[test]
    fn no_times_give_no_stats() {
        assert_eq!(Stats::new(Vec::new()), None);
    }

    #[test]
    fn runs_agree_only_when_enough_are_close() {
        assert!(!steady(&[10.0, 10.1]));
        assert!(steady(&[10.0, 10.1, 10.2, 30.0]));
        assert!(!steady(&[10.0, 10.1, 12.0]));
        assert!(steady(&[0.10, 0.11, 0.13]));
    }

    #[test]
    fn a_frame_lasts_until_its_last_pass_ends() {
        let pass = |start, end| PassTime {
            name: "pass",
            start,
            end,
        };
        assert_eq!(frame_time(&[pass(0.0, 5.0), pass(1.0, 3.0)]), 5.0);
    }
}
