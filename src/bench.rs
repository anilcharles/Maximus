//! Measures how long frames take, the same way every time.
//!
//! Each frame is drawn to a texture instead of a window, so the screen's refresh
//! rate has no effect. The camera path and the scene depend only on the frame
//! number. A frame starts when the graphics card has finished the one before it,
//! so that their times never overlap. That also means that a very light scene may
//! run the graphics card below its full clock speed.

use std::{error::Error, f32::consts::TAU, fs, path::Path, time::Instant};

use glam::Vec3;

use crate::{
    camera::Camera,
    gpu::Gpu,
    renderer::{Frame, Renderer},
};

const WIDTH: u32 = 2560;
const HEIGHT: u32 = 1440;
const RUNS: usize = 3;
/// Frames before measuring starts, and frames measured, in each run.
const LENGTH: (u32, u32) = (120, 600);
/// Without a graphics card the times mean nothing, so only show that it works.
const SOFTWARE_LENGTH: (u32, u32) = (2, 20);
/// Frames for one lap of the camera.
const LAP: u32 = 600;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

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

/// One lap around the cube every `LAP` frames.
fn camera(frame: u32) -> Camera {
    let angle = frame as f32 / LAP as f32 * TAU;
    let position = Vec3::new(angle.sin() * 5.0, 2.2, angle.cos() * 5.0);
    Camera::new(position, Vec3::Y)
}

struct Bench {
    gpu: Gpu,
    renderer: Renderer,
    output: wgpu::Texture,
    timers: Option<Timers>,
    warm_up_frames: u32,
    frames: u32,
}

struct Timers {
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    readback: wgpu::Buffer,
}

impl Timers {
    /// Makes room to time `frames` frames.
    fn new(gpu: &Gpu, frames: u32) -> Option<Self> {
        if !gpu
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
        {
            return None;
        }
        let count = frames * 2; // Each frame has a start and an end.
        let buffer = |label, usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: u64::from(count) * 8,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(Self {
            queries: gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("frame times"),
                ty: wgpu::QueryType::Timestamp,
                count,
            }),
            resolved: buffer(
                "frame times",
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            readback: buffer(
                "frame times readback",
                wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            ),
        })
    }

    /// The time of each frame of the last run, in milliseconds.
    fn read(&self, gpu: &Gpu) -> Result<Vec<f64>, Box<dyn Error>> {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.resolve_query_set(&self.queries, 0..self.queries.count(), &self.resolved, 0);
        encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.readback, 0, self.resolved.size());
        gpu.queue.submit([encoder.finish()]);
        let ticks: Vec<u64> = bytemuck::pod_collect_to_vec(&read_buffer(gpu, &self.readback)?);
        let period = f64::from(gpu.queue.get_timestamp_period());
        ticks
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[start, end]| {
                let ticks = end
                    .checked_sub(*start)
                    .filter(|_| *start != 0)
                    .ok_or("the graphics card returned an invalid time")?;
                Ok(ticks as f64 * period / 1.0e6)
            })
            .collect()
    }
}

fn read_buffer(gpu: &Gpu, buffer: &wgpu::Buffer) -> Result<Vec<u8>, Box<dyn Error>> {
    let (sender, receiver) = std::sync::mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |result| {
        let _ = sender.send(result);
    });
    gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
    receiver.recv()??;
    let data = buffer.get_mapped_range(..)?.to_vec();
    buffer.unmap();
    Ok(data)
}

impl Bench {
    fn new() -> Self {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None));
        let (warm_up_frames, frames) = if gpu.is_software() {
            SOFTWARE_LENGTH
        } else {
            LENGTH
        };
        Self {
            renderer: Renderer::new(&gpu.device, FORMAT, WIDTH, HEIGHT),
            output: gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("benchmark output"),
                size: wgpu::Extent3d {
                    width: WIDTH,
                    height: HEIGHT,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            }),
            timers: Timers::new(&gpu, frames),
            warm_up_frames,
            frames,
            gpu,
        }
    }

    /// Draws a frame and waits for it. Returns the processor time it took, in milliseconds.
    fn draw(&self, number: u32, timed: bool) -> Result<f64, Box<dyn Error>> {
        let start = Instant::now();
        let view = self.output.create_view(&Default::default());
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        let timestamps =
            self.timers
                .as_ref()
                .filter(|_| timed)
                .map(|timers| wgpu::RenderPassTimestampWrites {
                    query_set: &timers.queries,
                    beginning_of_pass_write_index: Some(number * 2),
                    end_of_pass_write_index: Some(number * 2 + 1),
                });
        // A fixed 60 frames per second, however long a frame really takes.
        let frame = Frame::demo(camera(number), number as f32 / 60.0);
        self.renderer
            .draw(&self.gpu.queue, &mut encoder, &view, &frame, timestamps);
        self.gpu.queue.submit([encoder.finish()]);
        let cpu_time = start.elapsed().as_secs_f64() * 1000.0;
        self.gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        Ok(cpu_time)
    }

    fn run(&self) -> Result<(Vec<f64>, Vec<f64>), Box<dyn Error>> {
        for frame in 0..self.warm_up_frames {
            self.draw(frame, false)?;
        }
        let cpu = (0..self.frames)
            .map(|frame| self.draw(frame, true))
            .collect::<Result<_, _>>()?;
        let gpu = match &self.timers {
            Some(timers) => timers.read(&self.gpu)?,
            None => Vec::new(),
        };
        Ok((cpu, gpu))
    }

    fn save_picture(&self, path: &Path) -> Result<(), Box<dyn Error>> {
        self.draw(75, false)?;
        let bytes_per_row = WIDTH * 4; // Already a multiple of 256, as copies require.
        let buffer = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("picture"),
            size: u64::from(bytes_per_row * HEIGHT),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: None,
                },
            },
            self.output.size(),
        );
        self.gpu.queue.submit([encoder.finish()]);
        let pixels = read_buffer(&self.gpu, &buffer)?;

        let mut png = png::Encoder::new(fs::File::create(path)?, WIDTH, HEIGHT);
        png.set_color(png::ColorType::Rgba);
        png.set_depth(png::BitDepth::Eight);
        png.write_header()?.write_image_data(&pixels)?;
        Ok(())
    }
}

/// Runs the benchmark, and writes `report.md` and `baseline.png` to `dir`.
pub fn run(dir: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(dir)?;
    let bench = Bench::new();
    let mut report = format!("# Benchmark\n\n{}\n", bench.gpu.report());
    if bench.gpu.is_software() {
        report += "**Not a valid measurement:** the processor stood in for a graphics card.\n\n";
    }
    if cfg!(debug_assertions) {
        report += "**Not a valid measurement:** this is a debug build. Use `--release`.\n\n";
    }
    report += &format!(
        "{WIDTH}x{HEIGHT}, {} frames per run after {} warm-up frames.\n\n\
         | Run | GPU average | GPU 99% | CPU average | CPU 99% |\n|---|---|---|---|---|\n",
        bench.frames, bench.warm_up_frames
    );
    for run in 1..=RUNS {
        let (cpu, gpu) = bench.run()?;
        let [gpu, cpu] = [gpu, cpu].map(|times| match Stats::new(times) {
            Some(stats) => format!("{:.3} ms | {:.3} ms", stats.average, stats.p99),
            None => "not measured | not measured".into(),
        });
        report += &format!("| {run} | {gpu} | {cpu} |\n");
    }
    let memory = match bench.gpu.allocated_memory() {
        Some(bytes) => format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0)),
        None => "not measured (the graphics API doesn't report it)".into(),
    };
    report += &format!("\nGPU memory: {memory}\n");
    bench.save_picture(&dir.join("baseline.png"))?;
    fs::write(dir.join("report.md"), &report)?;
    println!("{report}\nSaved in {}", dir.display());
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
}
