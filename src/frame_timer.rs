//! Writes how long every single frame took to a CSV file, without holding any frame up.
//!
//! The graphics card's times arrive a few frames later. They are picked up then, and a thread of
//! its own writes them, so that neither the graphics card nor the disk is ever waited for.

use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{BufWriter, Write},
    path::Path,
    sync::mpsc::{self, Sender},
    thread::JoinHandle,
    time::Instant,
};

use crate::{
    gpu::Gpu,
    profiler::{PassTime, Profiler, frame_time},
};

/// Frames whose times can be on the way at once. More than a graphics card ever queues.
const SLOTS: usize = 8;
const HEADER: &str = "frame,start_s,interval_ms,cpu_ms,gpu_ms,passes_ms";

/// How long one frame took. Times are in milliseconds.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameTimes {
    pub number: u64,
    /// In seconds since the first frame.
    pub start: f64,
    /// From the start of the frame before to the start of this one. `None` for the first.
    pub interval: Option<f64>,
    /// What the processor worked for the frame, without waiting for the screen.
    pub cpu: f64,
    /// `None` if the graphics card has no timers, or gave a time that makes no sense.
    pub gpu: Option<f64>,
    pub passes: Vec<PassTime>,
}

impl FrameTimes {
    /// A line of the file. An unknown time is empty, never 0.
    fn line(&self) -> String {
        let known = |time: Option<f64>| time.map_or(String::new(), |time| format!("{time:.4}"));
        let passes: Vec<_> = (self.passes.iter())
            .map(|pass| format!("{}={:.4}", pass.name, pass.end - pass.start))
            .collect();
        format!(
            "{},{:.6},{},{:.4},{},{}",
            self.number,
            self.start,
            known(self.interval),
            self.cpu,
            known(self.gpu),
            passes.join(";"),
        )
    }
}

/// Writes lines on its own thread, and finishes the file when dropped.
struct Writer {
    lines: Option<Sender<String>>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    fn new(path: &Path) -> Result<Self, String> {
        let failed = |error| format!("Could not write {}: {error}", path.display());
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(failed)?;
        }
        let mut file = BufWriter::new(File::create(path).map_err(failed)?);
        writeln!(file, "{HEADER}").map_err(failed)?;
        let (lines, received) = mpsc::channel::<String>();
        let name = path.display().to_string();
        let thread = std::thread::spawn(move || {
            let written = (received.iter())
                .try_for_each(|line| writeln!(file, "{line}"))
                .and_then(|()| file.flush());
            if let Err(error) = written {
                log::error!("could not write {name}: {error}");
            }
        });
        Ok(Self {
            lines: Some(lines),
            thread: Some(thread),
        })
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // Without a sender the thread comes to its end.
        self.lines = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub struct FrameTimer {
    writer: Option<Writer>,
    /// All frames so far, if they are wanted at the end.
    kept: Option<Vec<FrameTimes>>,
    slots: Vec<Profiler>,
    /// The frames whose times are on the way, with the slot of each.
    waiting: VecDeque<(FrameTimes, Option<usize>)>,
    first: Option<Instant>,
    last: Option<Instant>,
    number: u64,
}

impl FrameTimer {
    /// Writes to `file`, if there is one. With `keep`, `finish` returns all frames.
    pub fn new(gpu: &Gpu, file: Option<&Path>, keep: bool) -> Result<Self, String> {
        Ok(Self {
            writer: file.map(Writer::new).transpose()?,
            kept: keep.then(Vec::new),
            slots: (0..SLOTS).map_while(|_| Profiler::new(gpu, 1)).collect(),
            waiting: VecDeque::new(),
            first: None,
            last: None,
            number: 0,
        })
    }

    /// The slot that the next frame can use. `None` leaves its time on the graphics card unknown.
    fn free_slot(&self) -> Option<usize> {
        let taken = |slot| self.waiting.iter().any(|(_, used)| *used == Some(slot));
        (0..self.slots.len()).find(|&slot| !taken(slot))
    }

    /// Times one frame, which started at `start`. `draw` submits it and returns how many
    /// milliseconds of its time were spent waiting.
    pub fn frame(
        &mut self,
        gpu: &Gpu,
        start: Instant,
        draw: impl FnOnce(Option<&mut Profiler>) -> f64,
    ) {
        self.collect(gpu);
        let slot = self.free_slot();
        let waited = draw(slot.map(|slot| &mut self.slots[slot]));
        // Nothing was drawn with it, for example because the window is hidden.
        let slot = slot.filter(|&slot| self.slots[slot].has_frame());
        if let Some(slot) = slot {
            self.slots[slot].start_reading(gpu);
        }
        let milliseconds = |from: Instant, to: Instant| (to - from).as_secs_f64() * 1000.0;
        let first = *self.first.get_or_insert(start);
        let times = FrameTimes {
            number: self.number,
            start: (start - first).as_secs_f64(),
            interval: self.last.map(|last| milliseconds(last, start)),
            cpu: (milliseconds(start, Instant::now()) - waited).max(0.0),
            gpu: None,
            passes: Vec::new(),
        };
        self.number += 1;
        self.last = Some(start);
        self.waiting.push_back((times, slot));
    }

    /// Writes the frames whose times have arrived, in order.
    fn collect(&mut self, gpu: &Gpu) {
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        while let Some((times, slot)) = self.waiting.front_mut() {
            if let Some(slot) = *slot {
                match self.slots[slot].arrived(gpu) {
                    None => return,
                    Some(passes) => {
                        times.gpu = passes.as_deref().map(frame_time);
                        times.passes = passes.unwrap_or_default();
                    }
                }
            }
            let Some((times, _)) = self.waiting.pop_front() else {
                return;
            };
            if let Some(lines) = self.writer.as_ref().and_then(|w| w.lines.as_ref()) {
                let _ = lines.send(times.line());
            }
            if let Some(kept) = &mut self.kept {
                kept.push(times);
            }
        }
    }

    /// Waits for the last frames, finishes the file, and returns all frames if they were kept.
    pub fn finish(mut self, gpu: &Gpu) -> Vec<FrameTimes> {
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        self.collect(gpu);
        self.kept.take().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(gpu: Option<f64>) -> FrameTimes {
        FrameTimes {
            number: 3,
            start: 0.05,
            interval: Some(16.6),
            cpu: 0.5,
            gpu,
            passes: Vec::new(),
        }
    }

    #[test]
    fn an_unknown_time_is_empty() {
        assert_eq!(times(None).line(), "3,0.050000,16.6000,0.5000,,");
        let columns = HEADER.split(',').count();
        assert_eq!(times(Some(2.0)).line().split(',').count(), columns);
    }

    #[test]
    fn the_file_is_complete_once_the_writer_is_gone() {
        let folder = std::env::temp_dir().join(format!("maximus-times-{}", std::process::id()));
        let path = folder.join("new").join("frames.csv");
        let writer = Writer::new(&path).unwrap();
        let lines = writer.lines.as_ref().unwrap();
        for _ in 0..1000 {
            lines.send(times(Some(1.0)).line()).unwrap();
        }
        drop(writer);
        let text = fs::read_to_string(&path).unwrap();
        fs::remove_dir_all(folder).unwrap();
        assert_eq!(text.lines().count(), 1001);
    }
}
