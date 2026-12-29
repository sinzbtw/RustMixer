//! Per-input WASAPI timing diagnostics. Publication has one writer per stream group.
//! One paired timestamp belongs to the first frame of each shared-mode packet.
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};

use crate::clock_sync::{Point, Servo, State};
use std::sync::atomic::AtomicI32;

const SECOND: u64 = 10_000_000;
const WINDOW: u64 = 2 * SECOND;
const MAX_SPAN: u64 = 12 * SECOND;

#[derive(Default)]
pub(crate) struct Tracker {
    anchor: Option<(u64, u64)>,
    previous: u64,
    newest: Option<Point>,
    pub(crate) servo: Servo,
    expected: Option<u64>,
    peak: usize,
    window: (u64, u64),
    resets: u64,
    rejected: u64,
    windows: u64,
}

impl Tracker {
    fn rebase(&mut self) {
        self.anchor = None;
        self.window = (0, 0);
        self.resets += 1;
        self.newest = None;
    }

    pub(crate) fn observe(
        &mut self,
        position: u64,
        stamp: u64,
        frames: u32,
        bad_time: bool,
        gap: bool,
    ) {
        if gap || self.expected.is_some_and(|next| next != position) {
            self.rebase();
        }
        self.expected = position.checked_add(u64::from(frames));
        if bad_time || stamp == 0 || self.expected.is_none() {
            self.rejected += 1;
            self.newest = None;
            // A missing time does not make continuous audio discontinuous.
            return;
        }
        if let Some((first, start)) = self.anchor {
            if stamp <= self.previous || stamp - start > MAX_SPAN || position <= first {
                self.rebase();
            } else if stamp - start >= WINDOW {
                self.window = (position - first, stamp - start);
                self.windows += 1;
                self.anchor = None;
            }
        }
        self.previous = stamp;
        self.newest = Some(Point {
            position,
            tick: stamp,
            frequency: 0,
            epoch: self.resets,
        });
        if self.anchor.is_none() {
            self.anchor = Some((position, stamp));
        }
    }

    pub(crate) fn point(&self, rate: u32) -> Option<Point> {
        self.newest.map(|point| Point {
            frequency: rate.into(),
            ..point
        })
    }

    pub(crate) fn before_render(&mut self, queued: usize) {
        self.peak = self.peak.max(queued);
    }
}

/// The audio worker publishes a bounded snapshot. Only IPC formats these values.
#[derive(Default)]
pub(crate) struct Meter {
    version: AtomicU64,
    rate: AtomicU32,
    graph: AtomicU32,
    frames: AtomicU64,
    ticks: AtomicU64,
    windows: AtomicU64,
    rejected: AtomicU64,
    resets: AtomicU64,
    peak: AtomicU64,
    queued: AtomicU64,
    capacity: AtomicU64,
    mode: AtomicU32,
    delta: AtomicI32,
    trim: AtomicI32,
    pairs: AtomicU64,
    src_frames: AtomicU64,
    src_ticks: AtomicU64,
    master_delta: AtomicU64,
    master_hz: AtomicU64,
    master_ticks: AtomicU64,
    start_skew: AtomicI32,
    end_skew: AtomicI32,
}

impl Meter {
    pub(crate) fn clear(&self) {
        self.prepare(0, 0, 0);
    }

    pub(crate) fn prepare(&self, rate: u32, graph: u32, capacity: usize) {
        self.version.fetch_add(1, SeqCst);
        self.rate.store(rate, SeqCst);
        self.graph.store(graph, SeqCst);
        self.capacity.store(capacity as u64, SeqCst);
        self.frames.store(0, SeqCst);
        self.ticks.store(0, SeqCst);
        self.windows.store(0, SeqCst);
        self.rejected.store(0, SeqCst);
        self.resets.store(0, SeqCst);
        self.peak.store(0, SeqCst);
        self.queued.store(0, SeqCst);
        self.mode.store(0, SeqCst);
        self.delta.store(0, SeqCst);
        self.trim.store(0, SeqCst);
        self.pairs.store(0, SeqCst);
        self.src_frames.store(0, SeqCst);
        self.src_ticks.store(0, SeqCst);
        self.master_delta.store(0, SeqCst);
        self.master_hz.store(0, SeqCst);
        self.master_ticks.store(0, SeqCst);
        self.start_skew.store(0, SeqCst);
        self.end_skew.store(0, SeqCst);
        self.version.fetch_add(1, SeqCst);
    }

    pub(crate) fn publish(&self, tracker: &Tracker, queued: usize) {
        self.version.fetch_add(1, SeqCst);
        self.frames.store(tracker.window.0, SeqCst);
        self.ticks.store(tracker.window.1, SeqCst);
        self.windows.store(tracker.windows, SeqCst);
        self.rejected.store(tracker.rejected, SeqCst);
        self.resets.store(tracker.resets, SeqCst);
        self.peak.store(tracker.peak as u64, SeqCst);
        self.queued.store(queued as u64, SeqCst);
        let follow = tracker.servo.reading;
        self.mode.store(follow.state as u32, SeqCst);
        self.delta.store(follow.delta, SeqCst);
        self.trim.store(follow.trim, SeqCst);
        self.pairs.store(follow.windows, SeqCst);
        self.src_frames.store(follow.src_frames, SeqCst);
        self.src_ticks.store(follow.src_ticks, SeqCst);
        self.master_delta.store(follow.master_delta, SeqCst);
        self.master_hz.store(follow.master_hz, SeqCst);
        self.master_ticks.store(follow.master_ticks, SeqCst);
        self.start_skew.store(follow.start_skew, SeqCst);
        self.end_skew.store(follow.end_skew, SeqCst);
        self.version.fetch_add(1, SeqCst);
    }

    pub(crate) fn report(&self, port: u32) -> String {
        // The reader can retry. Keep formatting, division and allocation off the worker.
        for _ in 0..4 {
            let first = self.version.load(SeqCst);
            if first & 1 != 0 {
                continue;
            }
            let rate = self.rate.load(SeqCst);
            let graph = self.graph.load(SeqCst);
            let frames = self.frames.load(SeqCst);
            let ticks = self.ticks.load(SeqCst);
            let windows = self.windows.load(SeqCst);
            let rejected = self.rejected.load(SeqCst);
            let resets = self.resets.load(SeqCst);
            let peak = self.peak.load(SeqCst);
            let queued = self.queued.load(SeqCst);
            let capacity = self.capacity.load(SeqCst);
            let sync = State::from_wire(self.mode.load(SeqCst)).label();
            let delta = self.delta.load(SeqCst);
            let trim = self.trim.load(SeqCst);
            let pairs = self.pairs.load(SeqCst);
            let src_frames = self.src_frames.load(SeqCst);
            let src_ticks = self.src_ticks.load(SeqCst);
            let master_delta = self.master_delta.load(SeqCst);
            let master_hz = self.master_hz.load(SeqCst);
            let master_ticks = self.master_ticks.load(SeqCst);
            let start_skew = self.start_skew.load(SeqCst);
            let end_skew = self.end_skew.load(SeqCst);
            if self.version.load(SeqCst) != first {
                continue;
            }
            let nominal = f64::from(rate) * ticks as f64;
            let ppm = if nominal > 0. {
                let drift = (frames as f64 * SECOND as f64 / nominal - 1.) * 1e6;
                format!("{drift:.3}")
            } else {
                "pending".to_string()
            };
            return format!(
                "input={port} rate={rate} mix={graph} frames={frames} ticks_100ns={ticks} ppm={ppm} windows={windows} rejected={rejected} resets={resets} sync={sync} relative_ppb={delta} trim_ppb={trim} pairs={pairs} src_frames={src_frames} src_ticks={src_ticks} master_delta={master_delta} master_hz={master_hz} master_ticks={master_ticks} start_skew={start_skew} end_skew={end_skew} queued={queued} high={peak} capacity={capacity}"
            );
        }
        "clock busy".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drift_uses_first_packet_frames_and_rejects_bad_windows() {
        let meter = Meter::default();
        meter.prepare(48000, 44100, 1024);
        for (frames, expected) in [(96012, "125.000"), (95988, "-125.000"), (96000, "0.000")] {
            let mut clock = Tracker::default();
            let start = 12345678;
            clock.observe(881, start, 480, false, false);
            clock.observe(1361, start + 2, frames - 480, true, false);
            clock.observe(881 + u64::from(frames), start + WINDOW, 240, false, false);
            clock.before_render(441);
            clock.before_render(128);
            clock.servo = Servo::start(false);
            for n in 0..=200_u64 {
                let stamp = 1001 + n * 100000;
                let src = Point {
                    position: n * 480,
                    tick: stamp,
                    frequency: 48000,
                    epoch: 0,
                };
                let reference = Point {
                    frequency: 384000,
                    position: n * 480 * 8,
                    ..src
                };
                clock.servo.update(Some(src), Some(reference), 0, 48000);
            }
            meter.publish(&clock, 11);
            let wire = meter.report(3);
            assert!(wire.contains("sync=tracking relative_ppb=0 trim_ppb=0 pairs=1 "));
            assert!(wire.contains("src_frames=96000 src_ticks=20000000 master_delta=768000 master_hz=384000 master_ticks=20000000 start_skew=0 end_skew=0 "));
            assert!(wire.contains(&format!("ppm={expected} windows=1 rejected=1 resets=0")));
            assert!(wire.contains("queued=11 high=441 capacity=1024"));
            clock.observe(0, start + WINDOW + 50000, 480, false, false);
            meter.publish(&clock, 0);
            assert!(meter.report(3).contains("ppm=pending"));
            assert_eq!(clock.resets, 1);
            clock.observe(480, start + WINDOW, 480, false, false);
            clock.observe(960, start + WINDOW + 1, 480, false, true);
            assert_eq!(clock.resets, 3);
            clock.observe(1440, u64::MAX, 480, false, false);
            assert_eq!(clock.resets, 4);
            clock.observe(u64::MAX, 1, 480, false, false);
            assert_eq!(clock.rejected, 2);
        }
        meter.clear();
        assert!(
            meter
                .report(3)
                .contains("rate=0 mix=0 frames=0 ticks_100ns=0 ppm=pending")
        );
        meter.version.store(1, SeqCst);
        assert_eq!(meter.report(3), "clock busy");
    }
}
