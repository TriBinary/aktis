//! GPU time of the path tracer's passes (M15 task 8), so the viewport traces as much per
//! displayed frame as fits in a time budget. The unit of work is a band of rows (a pass is
//! several bands; with a budget, bands are small so a slow pass can span frames). Every batch
//! is timed from its first
//! submission to the GPU's work-done callback (wall time, which also counts work queued
//! before it). With `TIMESTAMP_QUERY` timestamps are written at the start of the batch's
//! first band and the end of its last, and used instead when they are plausible (end after
//! start, no longer than the wall time); after [`MAX_BAD_READINGS`] implausible readings in
//! a row they are no longer written (Metal on Apple Silicon gave `[0, 0]` and ends before
//! starts, 2026-12-04). One batch is measured at a time; results arrive a frame or two later.

use std::sync::atomic::{AtomicBool, Ordering};

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aktis_render::GpuContext;

/// Timestamp readings that may be implausible in a row before timestamps are dropped.
pub const MAX_BAD_READINGS: u32 = 3;

/// The timestamp query and its buffers.
struct Timestamps {
    query: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
    /// Nanoseconds per timestamp tick.
    period: f32,
}

/// A batch whose time hasn't been read yet.
struct Pending {
    /// Bands in the batch.
    passes: u32,
    /// Wall time from the first submission to the work-done callback.
    wall: Arc<Mutex<Option<Duration>>>,
    /// The timestamp buffer is mapped (only with timestamps written for the batch).
    mapped: Option<Arc<AtomicBool>>,
}

/// Measures one batch of passes at a time.
pub(crate) struct PassTimer {
    timestamps: Option<Timestamps>,
    /// Implausible timestamp readings in a row.
    bad: u32,
    pending: Option<Pending>,
    /// The batch being recorded: started at.
    recording: Option<Instant>,
}

impl PassTimer {
    /// Timestamps where the device has them, else wall-clock time only.
    pub(crate) fn new(gpu: &GpuContext) -> Self {
        let device = &gpu.device;
        let timestamps = device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
            .then(|| Timestamps {
                query: device.create_query_set(&wgpu::QuerySetDescriptor {
                    label: Some("aktis path tracer timer"),
                    ty: wgpu::QueryType::Timestamp,
                    count: 2,
                }),
                resolve: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("aktis path tracer timer resolve"),
                    size: 16,
                    usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                }),
                read: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("aktis path tracer timer read"),
                    size: 16,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                period: gpu.queue.get_timestamp_period(),
            });
        Self {
            timestamps,
            bad: 0,
            pending: None,
            recording: None,
        }
    }

    /// Whether timestamps are written (the device has them and they haven't proved
    /// implausible).
    pub(crate) fn uses_timestamps(&self) -> bool {
        self.timestamps.is_some() && self.bad < MAX_BAD_READINGS
    }

    /// Starts recording a batch if no measurement is in flight; returns whether it does.
    pub(crate) fn begin(&mut self) -> bool {
        if self.pending.is_some() {
            return false;
        }
        self.recording = Some(Instant::now());
        true
    }

    /// The timestamp writes for a band's compute pass: the start on the batch's first band,
    /// the end on its last. `None` when not recording or without timestamps.
    pub(crate) fn writes(
        &self,
        first: bool,
        last: bool,
    ) -> Option<wgpu::ComputePassTimestampWrites<'_>> {
        let t = self
            .timestamps
            .as_ref()
            .filter(|_| self.uses_timestamps())?;
        (self.recording.is_some() && (first || last)).then_some(wgpu::ComputePassTimestampWrites {
            query_set: &t.query,
            beginning_of_pass_write_index: first.then_some(0),
            end_of_pass_write_index: last.then_some(1),
        })
    }

    /// Ends the batch being recorded (after its last submission): `passes` bands.
    pub(crate) fn end(&mut self, gpu: &GpuContext, passes: u32) {
        let Some(started) = self.recording.take() else {
            return;
        };
        let mut mapped = None;
        if let Some(t) = self.timestamps.as_ref().filter(|_| self.uses_timestamps()) {
            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("aktis path tracer timer"),
                });
            encoder.resolve_query_set(&t.query, 0..2, &t.resolve, 0);
            encoder.copy_buffer_to_buffer(&t.resolve, 0, &t.read, 0, 16);
            gpu.queue.submit([encoder.finish()]);
            let flag = Arc::new(AtomicBool::new(false));
            let set = flag.clone();
            t.read
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |result| {
                    if result.is_ok() {
                        set.store(true, Ordering::Release);
                    }
                });
            mapped = Some(flag);
        }
        let wall = Arc::new(Mutex::new(None));
        let slot = wall.clone();
        gpu.queue.on_submitted_work_done(move || {
            *slot.lock().expect("timer slot") = Some(started.elapsed());
        });
        self.pending = Some(Pending {
            passes,
            wall,
            mapped,
        });
    }

    /// The last batch's GPU time and band count, once known (polls the device without
    /// blocking): the timestamps' time when plausible, else the wall time.
    pub(crate) fn poll(&mut self, gpu: &GpuContext) -> Option<(Duration, u32)> {
        let pending = self.pending.as_ref()?;
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        let wall = (*pending.wall.lock().expect("timer slot"))?;
        if let Some(flag) = &pending.mapped
            && !flag.load(Ordering::Acquire)
        {
            return None;
        }
        let passes = pending.passes;
        let read_timestamps = pending.mapped.is_some();
        self.pending = None;
        let mut time = wall;
        if read_timestamps && let Some(t) = &self.timestamps {
            let ticks: Option<[u64; 2]> = t
                .read
                .slice(..)
                .get_mapped_range()
                .ok()
                .map(|view| bytemuck::pod_read_unaligned(&view[..16]));
            t.read.unmap();
            match ticks.and_then(|[a, b]| plausible(a, b, t.period, wall)) {
                Some(gpu_time) => {
                    self.bad = 0;
                    time = gpu_time;
                }
                None => {
                    self.bad += 1;
                    if self.bad == MAX_BAD_READINGS {
                        log::warn!(
                            "GPU timestamps look wrong ({ticks:?}); timing passes by work-done callbacks"
                        );
                    }
                }
            }
        }
        Some((time, passes))
    }
}

/// The time between timestamps `start` and `end` (ticks of `period` ns), if it is plausible:
/// positive and no longer than `wall`, the batch's submit-to-done time.
pub fn plausible(start: u64, end: u64, period: f32, wall: Duration) -> Option<Duration> {
    let ns = end.checked_sub(start)? as f64 * f64::from(period);
    let time = Duration::from_nanos(ns as u64);
    (time > Duration::ZERO && time <= wall).then_some(time)
}

/// Most passes traced for one displayed frame.
pub const MAX_PASSES_PER_FRAME: u32 = 64;

/// The units of work (bands) the next frame traces: as many as fit in `budget` at the
/// measured time per unit (`batch` for `units`), at least 1, at most twice `current` (so the
/// count ramps up smoothly) and `max`.
pub fn next_pass_count(
    budget: Duration,
    batch: Duration,
    units: u32,
    current: u32,
    max: u32,
) -> u32 {
    let max = max.max(1);
    let per_unit = batch.as_secs_f64() / f64::from(units.max(1));
    let fit = if per_unit > 0.0 {
        (budget.as_secs_f64() / per_unit).floor()
    } else {
        f64::from(max)
    };
    let cap = current.max(1).saturating_mul(2).min(max);
    (fit.min(f64::from(u32::MAX)) as u32).clamp(1, cap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn implausible_timestamps_are_refused() {
        let wall = Duration::from_millis(5);
        assert_eq!(
            plausible(100, 2_100, 1.0, wall),
            Some(Duration::from_micros(2))
        );
        assert_eq!(
            plausible(100, 600, 2.0, wall),
            Some(Duration::from_nanos(1000))
        );
        assert_eq!(plausible(0, 0, 1.0, wall), None, "both zero (Metal)");
        assert_eq!(
            plausible(500, 100, 1.0, wall),
            None,
            "end before start (Metal)"
        );
        assert_eq!(
            plausible(0, 6_000_000, 1.0, wall),
            None,
            "longer than the wall time"
        );
    }

    #[test]
    fn pass_count_fills_the_budget_and_ramps_up() {
        let ms = Duration::from_millis;
        const M: u32 = MAX_PASSES_PER_FRAME;
        // 2 ms per pass in a 12 ms budget: 6, but at most double the current count.
        assert_eq!(next_pass_count(ms(12), ms(2), 1, 1, M), 2);
        assert_eq!(next_pass_count(ms(12), ms(4), 2, 2, M), 4);
        assert_eq!(next_pass_count(ms(12), ms(8), 4, 4, M), 6);
        assert_eq!(next_pass_count(ms(12), ms(12), 6, 6, M), 6, "steady");
        // A slower scene drops at once; never below 1.
        assert_eq!(next_pass_count(ms(12), ms(30), 6, 6, M), 2);
        assert_eq!(next_pass_count(ms(12), ms(50), 1, 2, M), 1);
        // Very fast passes stop at the cap.
        assert_eq!(
            next_pass_count(ms(12), Duration::ZERO, 1, 64, M),
            MAX_PASSES_PER_FRAME
        );
        assert_eq!(
            next_pass_count(ms(12), Duration::from_micros(10), 64, 64, M),
            MAX_PASSES_PER_FRAME
        );
        // In bands: the cap is passes × bands per pass.
        assert_eq!(next_pass_count(ms(12), ms(1), 1, 512, 4 * M), 12);
        assert_eq!(
            next_pass_count(ms(12), Duration::ZERO, 1, 1000, 4 * M),
            4 * M
        );
    }
}
