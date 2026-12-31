//! Times every pass of a frame on the graphics card.

use std::error::Error;

use crate::gpu::Gpu;

const MAX_PASSES: u32 = 96;
const QUERIES: u32 = MAX_PASSES * 2; // Each pass has a start and an end.
/// The results of one frame. Also a multiple of 256, as copying them requires.
const FRAME_BYTES: u64 = QUERIES as u64 * 8;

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
