//! One test of the whole engine on a real graphics card, for the script `gpu-test`.
//!
//! It draws a scene to pictures and measures it, then opens the same scene in the editor's window
//! and closes it again. The processor or a virtual graphics card always fails the test, for the
//! pictures and for the window, so a pass can only come from a real one.

use std::{
    error::Error,
    fmt::Write,
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use crate::{
    bench::{self, Bench, Stats},
    gpu::Gpu,
    picture::Picture,
    scenes,
    settings::Settings,
};

/// Frames before measuring starts, and frames measured.
const LENGTH: (u32, u32) = (120, 600);
/// Without a graphics card the numbers mean nothing, so only show that it works.
const SOFTWARE_LENGTH: (u32, u32) = (2, 20);
/// The frame that the pictures of the examples show.
const EXAMPLE_FRAME: u32 = 270;
/// How far a picture may be from the example, from 0 to 255. The same frame on another graphics
/// card is about 1 away, a scene without its lamps more than 3, and another scene more than 40.
const MOST_DIFFERENCE: f32 = 2.5;
/// Testing a scene takes much less. This is for a graphics card that never answers.
const TIME_LIMIT: Duration = Duration::from_secs(10 * 60); // For each scene.

/// What was found, and whether it is good.
pub struct Report {
    dir: PathBuf,
    text: String,
    failures: Vec<String>,
}

impl Report {
    fn check(&mut self, good: bool, what: &str) {
        let word = if good { "ok" } else { "**failed**" };
        self.text += &format!("- {word}: {what}\n");
        println!("{}: {what}", if good { "ok" } else { "FAILED" });
        if !good {
            self.failures.push(what.into());
        }
    }

    fn save(&self, result: &str) -> Result<(), Box<dyn Error>> {
        let text = format!("# GPU test\n\nResult: **{result}**\n\n{}", self.text);
        Ok(fs::write(self.dir.join("report.md"), text)?)
    }

    /// Adds what happened in the window, and gives an error if anything failed.
    pub fn finish(mut self, window: &WindowTest) -> Result<(), Box<dyn Error>> {
        self.text += "\n## The editor\n\n";
        match window.fps() {
            Some(fps) => self.check(
                true,
                &format!(
                    "the editor showed {} frames and closed: {fps:.0} FPS, at most what the screen can show",
                    WindowTest::FRAMES
                ),
            ),
            None => self.check(
                false,
                &format!(
                    "the editor showed only {} of {} frames within the limit of {:?}. It may have been closed, hidden or slow, or the screen was off or locked",
                    window.shown,
                    WindowTest::FRAMES,
                    WindowTest::PATIENCE
                ),
            ),
        }
        self.check(window.real, "a real graphics card drew the editor");
        if self.failures.is_empty() {
            return self.save("PASS");
        }
        self.save("FAIL")?;
        Err(format!("the GPU test failed: {}", self.failures.join("; ")).into())
    }
}

/// Counts the frames that the editor's window shows, and says when to close it.
pub struct WindowTest {
    opened: Instant,
    first: Option<Instant>,
    last: Option<Instant>,
    shown: u32,
    /// If a real graphics card drew the window. It can be another one than for the pictures.
    pub real: bool,
}

impl WindowTest {
    const FRAMES: u32 = 120;
    /// A window that is hidden, or on a screen that is off, is never drawn.
    const PATIENCE: Duration = Duration::from_secs(30);

    pub fn new() -> Self {
        Self {
            opened: Instant::now(),
            first: None,
            last: None,
            shown: 0,
            real: false,
        }
    }

    /// Counts a frame. True if the window has been open for long enough.
    pub fn frame(&mut self, shown: bool) -> bool {
        if shown && self.shown < Self::FRAMES {
            let now = Instant::now();
            self.first.get_or_insert(now);
            self.last = Some(now);
            self.shown += 1;
        }
        self.shown == Self::FRAMES || self.opened.elapsed() > Self::PATIENCE
    }

    /// `None` if not enough frames were shown.
    fn fps(&self) -> Option<f64> {
        let time = self.last? - self.first?;
        (self.shown == Self::FRAMES)
            .then(|| f64::from(Self::FRAMES - 1) / time.as_secs_f64().max(1.0e-9))
    }
}

/// Draws and measures the scenes, and saves the pictures. The window comes after this.
pub fn run(dir: PathBuf, names: &[String]) -> Result<Report, Box<dyn Error>> {
    let limit = TIME_LIMIT * names.len() as u32;
    std::thread::spawn(move || {
        std::thread::sleep(limit);
        eprintln!("the GPU test failed: it did not finish in {limit:?}");
        std::process::exit(1);
    });
    if let Some(name) = names
        .iter()
        .find(|name| !scenes::TEST_SCENES.contains(&name.as_str()))
    {
        let known = scenes::TEST_SCENES.join(", ");
        return Err(format!("{name:?} can't be tested (choose from: {known})").into());
    }
    fs::create_dir_all(&dir)?;
    let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, false));
    let name = gpu.adapter.get_info().name;
    println!("Graphics card: {name}");
    let mut report = Report {
        dir,
        text: gpu.report() + "\n## Checks\n\n",
        failures: Vec::new(),
    };
    report.check(
        gpu.is_real(),
        &if gpu.is_real() {
            format!("{name} is a real graphics card")
        } else {
            format!("{name} is not a graphics card, so this says nothing about one")
        },
    );
    report.check(!cfg!(debug_assertions), "this is a release build");
    for name in names {
        // What is known so far, in case drawing stops the program.
        report.save("not finished")?;
        test_scene(&mut report, &gpu, name)?;
    }
    report.save("not finished")?;
    Ok(report)
}

fn test_scene(report: &mut Report, gpu: &Gpu, name: &str) -> Result<(), Box<dyn Error>> {
    // What the examples show.
    let settings = Settings::default();
    println!("Drawing {name}");
    write!(report.text, "\n## {name}\n\n")?;
    let (warm_up, frames) = if gpu.is_software() {
        SOFTWARE_LENGTH
    } else {
        LENGTH
    };
    let mut bench = Bench::new(gpu, name, frames)?;

    for number in 0..warm_up {
        bench.draw(&bench.frame(number, settings), false)?;
    }
    let start = Instant::now();
    let mut times = Vec::new();
    for number in 0..frames {
        let start = Instant::now();
        bench.draw(&bench.frame(number, settings), true)?;
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let fps = f64::from(frames) / start.elapsed().as_secs_f64();
    let slowest = Stats::new(times).ok_or("no frames were measured")?.p99;
    let on_card = match bench.gpu_time()? {
        Some(time) => format!("{:.2} ms on average on the graphics card", time.average),
        None => "the graphics card has no timers".into(),
    };
    let size = bench::SIZE;
    // No limit is set for the speed, so this can't fail.
    let speed = format!(
        "{fps:.1} FPS at {}x{}, 99% of frames within {slowest:.2} ms, {on_card}",
        size.x, size.y
    );
    println!("{speed}");
    write!(report.text, "{speed}\n\n")?;

    // The processor would take minutes for all of them.
    let numbers = if gpu.is_software() {
        &[EXAMPLE_FRAME][..]
    } else {
        &bench::PICTURE_FRAMES[..]
    };
    for &number in numbers {
        let picture = bench.picture(number, settings)?;
        let file = format!("{name}-{number}.png");
        picture.save(&report.dir.join(&file))?;
        println!("Saved {file}");
        if number == EXAMPLE_FRAME {
            let example = scenes::picture(name).ok_or("the scene has no example picture")?;
            let difference = difference(&picture, &example);
            report.check(
                difference <= MOST_DIFFERENCE,
                &format!(
                    "{file} is {difference:.1} away from assets/examples/{name}.png, of at most {MOST_DIFFERENCE}"
                ),
            );
        }
    }
    Ok(())
}

/// How far the colors of two pictures are apart, from 0 to 255, when both are made very small.
/// That leaves out the differences between graphics cards, and also small mistakes.
fn difference(picture: &Picture, example: &egui::ColorImage) -> f32 {
    let size = picture.size();
    let [width, height] = example.resolution();
    // The example is as high as the picture, and cut off at the sides.
    let kept = (size.y as usize * width / height).min(size.x as usize);
    let left = (size.x as usize - kept) / 2;
    let picture = blocks([kept, size.y as usize], |x, y| picture.pixel(left + x, y));
    let example = example_blocks(example);
    let apart = picture.iter().zip(&example).map(|(a, b)| (a - b).abs());
    apart.sum::<f32>() / example.len() as f32
}

fn example_blocks(example: &egui::ColorImage) -> Vec<f32> {
    let width = example.resolution()[0];
    blocks(example.resolution(), |x, y| {
        let [r, g, b, _] = example.pixels()[y * width + x].to_array();
        [r, g, b]
    })
}

/// The average colors of 48 x 30 parts of a picture, which must be at least that large.
fn blocks([width, height]: [usize; 2], pixel: impl Fn(usize, usize) -> [u8; 3]) -> Vec<f32> {
    const PARTS: [usize; 2] = [48, 30];
    let mut colors = Vec::with_capacity(PARTS[0] * PARTS[1] * 3);
    for row in 0..PARTS[1] {
        for column in 0..PARTS[0] {
            let mut sum = [0_u64; 3];
            let mut count = 0;
            for y in row * height / PARTS[1]..(row + 1) * height / PARTS[1] {
                for x in column * width / PARTS[0]..(column + 1) * width / PARTS[0] {
                    for (sum, color) in sum.iter_mut().zip(pixel(x, y)) {
                        *sum += u64::from(color);
                    }
                    count += 1;
                }
            }
            colors.extend(sum.map(|sum| sum as f32 / count as f32));
        }
    }
    colors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_test_scene_has_an_example_unlike_the_others() {
        let small = |name| example_blocks(&scenes::picture(name).unwrap());
        for a in scenes::TEST_SCENES {
            for b in scenes::TEST_SCENES {
                let (first, second) = (small(a), small(b));
                let apart = first.iter().zip(&second).map(|(a, b)| (a - b).abs());
                let difference = apart.sum::<f32>() / first.len() as f32;
                assert_eq!(difference <= MOST_DIFFERENCE, a == b, "{a} and {b}");
            }
        }
    }

    #[test]
    fn the_window_closes_after_enough_frames() {
        let mut test = WindowTest::new();
        for _ in 1..WindowTest::FRAMES {
            assert!(!test.frame(true));
            assert!(!test.frame(false));
        }
        assert!(test.fps().is_none());
        assert!(test.frame(true));
        assert!(test.fps().is_some());
    }
}
