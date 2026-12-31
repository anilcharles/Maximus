//! Compares ways to light the probes with the same number of rays. See docs/demand-probes.md.

use std::{error::Error, fmt::Write, path::Path};

use glam::{UVec2, uvec2};

use crate::{
    gpu::Gpu,
    picture::{self, Canvas, Picture},
    probes::{PLAN, Plan},
    reference::Reference,
    renderer::{Frame, Renderer},
    scenes,
    settings::Settings,
};

const SIZE: UVec2 = uvec2(640, 360);
/// How often all probes are lit for the pictures that count as right.
const EXACT: u32 = 40;

fn frame(renderer: &Renderer, number: u32, settings: Settings) -> Frame {
    let time = number as f32 / 60.0;
    Frame {
        camera: (renderer.scene.path)(time),
        time,
        settings,
        grid: false,
    }
}

fn root_mean_square(a: &Picture, b: &Picture) -> f64 {
    let sum: f64 = (a.values().iter().zip(b.values()))
        .map(|(a, b)| (f64::from(*a) - f64::from(*b)).powi(2))
        .sum();
    (sum / a.values().len() as f64).sqrt()
}

/// `plans` are like `512:0:8`: budget, demand and memory.
pub fn run(
    dir: &Path,
    scenes: &[String],
    plans: &[String],
    samples: u32,
) -> Result<(), Box<dyn Error>> {
    std::fs::create_dir_all(dir)?;
    let settings = Settings::parse("high+scale100")?;
    let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
    let start: u32 = std::env::var("LAB_START").map_or(60, |text| text.parse().unwrap());
    let from: u32 = std::env::var("LAB_FROM").map_or(start, |text| text.parse().unwrap());
    // After the lead-in, pictures every few frames, in pairs of neighbors to see flicker.
    let checks: Vec<u32> = (0..3)
        .flat_map(|i| [89 + 30 * i, 90 + 30 * i])
        .map(|n| n + start - 60)
        .collect();
    for name in scenes {
        let new = || -> Result<Renderer, Box<dyn Error>> {
            let scene = scenes::by_name(name).ok_or("unknown scene")?;
            Ok(Renderer::new(&gpu, scene, picture::FORMAT, SIZE))
        };
        let canvas = Canvas::new(&gpu, SIZE);
        let mut right = Vec::new();
        let mut traced = Vec::new();
        let mut renderer = new()?;
        *PLAN.lock()? = Plan {
            budget: 512,
            demand: 0,
            memory: 8,
            exact: EXACT,
        };
        for &number in &checks {
            let path = dir.join(format!("{name}-{number}-exact.png"));
            if !path.exists() {
                if let Some(probes) = renderer.probes() {
                    probes.restart();
                }
                let frame = frame(&renderer, number, settings);
                // Twice: the first makes the probes.
                renderer.draw(&canvas.view, &frame, None);
                gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
                canvas.read(&gpu)?.save(&path)?;
            }
            right.push(Picture::load(&path)?);
            let path = dir.join(format!("{name}-{number}-traced.png"));
            if samples > 1 && number % 2 == 0 && !path.exists() {
                let mut reference = Reference::new(&gpu, &renderer)?;
                let frame = frame(&renderer, number, settings);
                reference.draw(&gpu, &mut renderer, &canvas.view, &frame, samples)?;
                canvas.read(&gpu)?.save(&path)?;
            }
            traced.push(path.exists().then(|| Picture::load(&path)).transpose()?);
        }
        drop(renderer);
        for text in plans {
            let numbers: Vec<u32> = text.split(':').map(str::parse).collect::<Result<_, _>>()?;
            *PLAN.lock()? = Plan {
                budget: numbers[0],
                demand: numbers[1],
                memory: numbers[2],
                exact: 0,
            };
            let mut renderer = new()?;
            let (mut errors, mut flips, mut from_traced) = (Vec::new(), Vec::new(), Vec::new());
            let mut pictures: Vec<Picture> = Vec::new();
            for number in from..=*checks.last().unwrap() {
                let frame = frame(&renderer, number, settings);
                renderer.draw(&canvas.view, &frame, None);
                gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
                let Some(at) = checks.iter().position(|check| *check == number) else {
                    continue;
                };
                let picture = canvas.read(&gpu)?;
                errors.push(root_mean_square(&picture, &right[at]));
                flips.push(f64::from(picture.flip(&right[at])?.0));
                if let Some(traced) = &traced[at] {
                    from_traced.push(f64::from(picture.flip(traced)?.0));
                }
                picture
                    .save(&dir.join(format!("{name}-{number}-{}.png", text.replace(':', "_"))))?;
                pictures.push(picture);
            }
            // How much the error changes from one frame to the next.
            let flicker: f64 = (0..checks.len() / 2)
                .map(|i| {
                    let error = |at: usize, p: usize| {
                        f64::from(pictures[at].values()[p]) - f64::from(right[at].values()[p])
                    };
                    let count = pictures[0].values().len();
                    let sum: f64 = (0..count)
                        .map(|p| (error(2 * i + 1, p) - error(2 * i, p)).powi(2))
                        .sum();
                    (sum / count as f64).sqrt()
                })
                .sum::<f64>()
                / (checks.len() / 2) as f64;
            let mean = |values: &[f64]| values.iter().sum::<f64>() / values.len().max(1) as f64;
            let mut line = format!(
                "{name},{},{},{},{:.4},{:.5},{:.4},{:.5}",
                numbers[0],
                numbers[1],
                numbers[2],
                mean(&errors),
                mean(&flips),
                flicker,
                mean(&from_traced)
            );
            for error in &errors {
                write!(line, ",{error:.3}")?;
            }
            println!("{line}");
        }
    }
    Ok(())
}
