//! Times every pass of a frame on the graphics card.

use std::{
    error::Error,
    sync::mpsc::{self, TryRecvError},
    task::Poll,
};

use crate::gpu::Gpu;

const MAX_PASSES: u32 = 256;
const QUERIES: u32 = MAX_PASSES * 2; // Each pass has a start and an end.
/// The results of one frame. Also a multiple of 256, as copying them requires.
const FRAME_BYTES: u64 = QUERIES as u64 * 8;

/// Times the passes of a few frames, which are then read all at once, while the program waits.
pub struct Profiler {
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    readback: wgpu::Buffer,
    /// The names of the passes of each frame since the last `read`.
    frames: Vec<Vec<&'static str>>,
}

/// When a pass started and ended, in milliseconds since the frame's first pass started.
pub struct PassTime {
    pub name: &'static str,
    pub start: f64,
    pub end: f64,
}

impl Profiler {
    /// Makes room for `frames` frames. `None` if the graphics card has no timers.
    pub fn new(gpu: &Gpu, frames: u32) -> Option<Self> {
        if !gpu
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
        {
            return None;
        }
        let buffer = |label, usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: u64::from(frames) * FRAME_BYTES,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(Self {
            queries: gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("pass times"),
                ty: wgpu::QueryType::Timestamp,
                count: QUERIES,
            }),
            resolved: buffer(
                "pass times",
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            readback: buffer(
                "pass times readback",
                wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            ),
            frames: Vec::new(),
        })
    }

    pub fn start_frame(&mut self) {
        self.frames.push(Vec::new());
    }

    /// Reserves two timers for a pass, and returns the first.
    fn add(&mut self, name: &'static str) -> u32 {
        let passes = self.frames.last_mut().expect("a frame was started");
        assert!(
            passes.len() < MAX_PASSES as usize,
            "too many passes to time"
        );
        passes.push(name);
        (passes.len() as u32 - 1) * 2
    }

    pub fn render(&mut self, name: &'static str) -> wgpu::RenderPassTimestampWrites<'_> {
        let first = self.add(name);
        wgpu::RenderPassTimestampWrites {
            query_set: &self.queries,
            beginning_of_pass_write_index: Some(first),
            end_of_pass_write_index: Some(first + 1),
        }
    }

    /// One of several passes that are timed together, from the start of the first to the end of
    /// the last. No other pass may be timed in between.
    pub fn render_part(
        &mut self,
        name: &'static str,
        is_first: bool,
        is_last: bool,
    ) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        let first = match is_first {
            true => self.add(name),
            false => (self.frames.last()?.len() as u32).checked_sub(1)? * 2,
        };
        (is_first || is_last).then(|| wgpu::RenderPassTimestampWrites {
            query_set: &self.queries,
            beginning_of_pass_write_index: is_first.then_some(first),
            end_of_pass_write_index: is_last.then_some(first + 1),
        })
    }

    pub fn compute(&mut self, name: &'static str) -> wgpu::ComputePassTimestampWrites<'_> {
        let first = self.add(name);
        wgpu::ComputePassTimestampWrites {
            query_set: &self.queries,
            beginning_of_pass_write_index: Some(first),
            end_of_pass_write_index: Some(first + 1),
        }
    }

    pub fn end_frame(&self, encoder: &mut wgpu::CommandEncoder) {
        let count = self.frames.last().expect("a frame was started").len() as u32 * 2;
        let offset = (self.frames.len() as u64 - 1) * FRAME_BYTES;
        encoder.resolve_query_set(&self.queries, 0..count, &self.resolved, offset);
    }

    /// The times of every frame since the last `read`.
    pub fn read(&mut self, gpu: &Gpu) -> Result<Vec<Vec<PassTime>>, Box<dyn Error>> {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.readback, 0, self.resolved.size());
        gpu.queue.submit([encoder.finish()]);
        let ticks: Vec<u64> = bytemuck::pod_collect_to_vec(&gpu.read_buffer(&self.readback)?);
        let period = f64::from(gpu.queue.get_timestamp_period());
        let frames = std::mem::take(&mut self.frames);
        frames
            .into_iter()
            .zip(ticks.chunks(QUERIES as usize))
            .map(|(names, ticks)| {
                let ticks = &ticks[..names.len() * 2];
                let first = ticks.iter().copied().min().unwrap_or(0);
                let time = |tick: u64| (tick - first) as f64 * period / 1.0e6;
                names
                    .into_iter()
                    .zip(ticks.as_chunks::<2>().0)
                    .map(|(name, &[start, end])| {
                        if start == 0 || end < start {
                            return Err("the graphics card returned an invalid time".into());
                        }
                        Ok(PassTime {
                            name,
                            start: time(start),
                            end: time(end),
                        })
                    })
                    .collect()
            })
            .collect()
    }
}

/// How long the graphics card worked on a frame, in seconds.
#[derive(Debug, PartialEq)]
pub struct Work {
    pub whole: f32,
    /// On each pass. Passes can overlap, so they can add up to more.
    pub passes: Vec<(&'static str, f32)>,
}

/// The times in a buffer that are on their way from the graphics card, without waiting for them.
pub struct Reading {
    buffer: wgpu::Buffer,
    /// Tells whether it worked.
    arrived: mpsc::Receiver<bool>,
}

impl Reading {
    /// Call after submitting what writes to `buffer`, which nothing may use until `ticks` is ready.
    pub fn start(buffer: &wgpu::Buffer) -> Self {
        let (sender, arrived) = mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            let _ = sender.send(result.is_ok());
        });
        Self {
            buffer: buffer.clone(),
            arrived,
        }
    }

    /// Drop this once it is ready. `None` stands for a failure.
    pub fn ticks(&self, gpu: &Gpu) -> Poll<Option<Vec<u64>>> {
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        match self.arrived.try_recv() {
            Err(TryRecvError::Empty) => return Poll::Pending,
            Ok(true) => {}
            _ => return Poll::Ready(None),
        }
        let range = self.buffer.get_mapped_range(..).ok();
        let ticks = range.map(|range| bytemuck::pod_collect_to_vec(&range));
        self.buffer.unmap();
        Poll::Ready(ticks)
    }
}

/// Times whole frames while the editor goes on, one after another, without waiting for them.
pub struct FrameTimer {
    profiler: Profiler,
    /// The times of the last frame.
    running: Option<Reading>,
}

impl FrameTimer {
    /// `None` if the graphics card has no timers.
    pub fn new(gpu: &Gpu) -> Option<Self> {
        Some(Self {
            profiler: Profiler::new(gpu, 1)?,
            running: None,
        })
    }

    /// For the next frame. `None` while the times of an earlier one are on their way.
    pub fn profiler(&mut self) -> Option<&mut Profiler> {
        self.running.is_none().then_some(&mut self.profiler)
    }

    /// Call after a frame was drawn with the profiler.
    pub fn start_reading(&mut self, gpu: &Gpu) {
        let Profiler {
            resolved, readback, ..
        } = &self.profiler;
        if self.running.is_some() || self.profiler.frames.is_empty() {
            return;
        }
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(resolved, 0, readback, 0, resolved.size());
        gpu.queue.submit([encoder.finish()]);
        self.running = Some(Reading::start(readback));
    }

    /// How long the graphics card worked on the last frame that was timed, once that is known.
    pub fn read(&mut self, gpu: &Gpu) -> Option<Work> {
        let Poll::Ready(ticks) = self.running.as_ref()?.ticks(gpu) else {
            return None;
        };
        self.running = None;
        let names = self.profiler.frames.drain(..).next()?;
        let ticks = ticks?;
        let ticks = &ticks[..names.len() * 2];
        let period = f64::from(gpu.queue.get_timestamp_period());
        let seconds = |ticks: u64| (ticks as f64 * period / 1e9) as f32;
        let passes = names.into_iter().zip(ticks.as_chunks::<2>().0);
        Some(Work {
            whole: seconds(whole_time(ticks)?),
            passes: passes
                .filter_map(|(name, pass)| Some((name, seconds(whole_time(pass)?))))
                .collect(),
        })
    }
}

/// From the start of the first pass to the end of the last. Some graphics cards now and then give
/// times that make no sense, which don't count.
fn whole_time(ticks: &[u64]) -> Option<u64> {
    let passes = ticks.as_chunks::<2>().0;
    let is_known = |&&[start, end]: &&[u64; 2]| start > 0 && end >= start && end < u64::MAX;
    let start = passes.iter().filter(is_known).map(|pass| pass[0]).min()?;
    let end = passes.iter().filter(is_known).map(|pass| pass[1]).max()?;
    Some(end - start).filter(|time| *time > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_lasts_from_its_first_pass_to_its_last() {
        // Passes can overlap, and two have no valid time.
        assert_eq!(
            whole_time(&[100, 140, 120, 190, 0, 900, 110, u64::MAX]),
            Some(90)
        );
        assert_eq!(whole_time(&[]), None);
        assert_eq!(whole_time(&[50, 20]), None);
    }
}
