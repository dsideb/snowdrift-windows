//! Frame pacing statistics for one monitor's frame loop.
//! Port of snowdrift-gnome's `src/core/frameStats.ts`, plus GPU time.
//!
//! Records, per frame, the time since the previous frame, the CPU time our own
//! frame took and (when the GPU has reported it) the GPU time of the draw. A
//! frame counts as dropped when its interval is above 1.5x the median.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Summary {
    pub frames: usize,
    pub fps: f64,
    pub median_ms: f64,
    pub worst_ms: f64,
    pub dropped: usize,
    pub missed: usize,
    pub work_mean_ms: f64,
    pub work_max_ms: f64,
    pub gpu_mean_ms: f64,
    pub gpu_max_ms: f64,
}

pub struct FrameStats {
    intervals: Vec<f64>,
    work: Vec<f64>,
    gpu: Vec<f64>,
    capacity: usize,
}

impl FrameStats {
    pub fn new(capacity: usize) -> Self {
        Self {
            intervals: Vec::with_capacity(capacity),
            work: Vec::with_capacity(capacity),
            gpu: Vec::with_capacity(capacity),
            capacity,
        }
    }

    /// Records one frame, times in microseconds. Past capacity frames are ignored.
    pub fn record(&mut self, interval_us: f64, work_us: f64) {
        if self.intervals.len() < self.capacity {
            self.intervals.push(interval_us);
            self.work.push(work_us);
        }
    }

    /// Records the GPU time of one draw, microseconds (arrives a few frames late).
    pub fn record_gpu(&mut self, gpu_us: f64) {
        if self.gpu.len() < self.capacity {
            self.gpu.push(gpu_us);
        }
    }

    pub fn len(&self) -> usize {
        self.intervals.len()
    }

    pub fn is_empty(&self) -> bool {
        self.intervals.is_empty()
    }

    pub fn reset(&mut self) {
        self.intervals.clear();
        self.work.clear();
        self.gpu.clear();
    }

    pub fn summary(&self) -> Summary {
        let n = self.intervals.len();
        let mut s = Summary::default();
        let (gpu_mean, gpu_max) = mean_max(&self.gpu);
        s.gpu_mean_ms = gpu_mean / 1000.0;
        s.gpu_max_ms = gpu_max / 1000.0;
        if n == 0 {
            return s;
        }
        let mut sorted = self.intervals.clone();
        sorted.sort_by(f64::total_cmp);
        let median = if n % 2 == 1 {
            sorted[(n - 1) / 2]
        } else {
            (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0
        };
        let total: f64 = self.intervals.iter().sum();
        for &iv in &self.intervals {
            if median > 0.0 && iv > 1.5 * median {
                s.dropped += 1;
                s.missed += ((iv / median).round() as usize).saturating_sub(1);
            }
        }
        let (work_mean, work_max) = mean_max(&self.work);
        s.frames = n;
        s.fps = if total > 0.0 {
            n as f64 * 1e6 / total
        } else {
            0.0
        };
        s.median_ms = median / 1000.0;
        s.worst_ms = sorted[n - 1] / 1000.0;
        s.work_mean_ms = work_mean / 1000.0;
        s.work_max_ms = work_max / 1000.0;
        s
    }
}

fn mean_max(xs: &[f64]) -> (f64, f64) {
    if xs.is_empty() {
        return (0.0, 0.0);
    }
    let max = xs.iter().copied().fold(0.0, f64::max);
    (xs.iter().sum::<f64>() / xs.len() as f64, max)
}

pub fn format_summary(label: &str, s: &Summary) -> String {
    format!(
        "{label}: {} frames, {:.1} fps, median {:.2} ms, worst {:.1} ms, dropped {} (~{} missed), \
         cpu {:.3} ms mean / {:.3} ms max, gpu {:.3} ms mean / {:.3} ms max",
        s.frames,
        s.fps,
        s.median_ms,
        s.worst_ms,
        s.dropped,
        s.missed,
        s.work_mean_ms,
        s.work_max_ms,
        s.gpu_mean_ms,
        s.gpu_max_ms
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_60fps_has_no_drops() {
        let mut f = FrameStats::new(1000);
        for _ in 0..600 {
            f.record(16_667.0, 50.0);
        }
        let s = f.summary();
        assert_eq!(s.dropped, 0);
        assert!((s.fps - 60.0).abs() < 0.1);
        assert!((s.work_mean_ms - 0.05).abs() < 1e-9);
    }

    #[test]
    fn long_frames_count_as_dropped() {
        let mut f = FrameStats::new(1000);
        for i in 0..100 {
            f.record(if i == 50 { 50_000.0 } else { 16_667.0 }, 10.0);
        }
        let s = f.summary();
        assert_eq!(s.dropped, 1);
        assert_eq!(s.missed, 2);
        assert!((s.worst_ms - 50.0).abs() < 1e-9);
    }

    #[test]
    fn capacity_is_respected() {
        let mut f = FrameStats::new(3);
        for _ in 0..10 {
            f.record(1.0, 1.0);
        }
        assert_eq!(f.len(), 3);
    }
}
