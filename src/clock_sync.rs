//! Bounded relative clock follower. Device positions and QPC stay on the service thread.
use crate::resample::LIMIT_PPB;

const HZ: u64 = 10_000_000;
const WINDOW: u64 = HZ * 2;
const SKEW: u64 = HZ / 20;
const STALE: u64 = HZ;
const SLEW: u64 = 100_000; // parts per billion per second

#[derive(Clone, Copy)]
pub(crate) struct Point {
    pub position: u64,
    pub tick: u64,
    pub frequency: u64,
    pub epoch: u64,
}

impl Point {
    fn speed(self, start: Self) -> Option<f64> {
        let elapsed = self.tick.checked_sub(start.tick)?;
        let distance = self.position.checked_sub(start.position)?;
        if !(WINDOW..=WINDOW * 2).contains(&elapsed)
            || self.frequency == 0
            || self.frequency != start.frequency
            || self.epoch != start.epoch
        {
            return None;
        }
        let speed = distance as f64 * HZ as f64 / (self.frequency as f64 * elapsed as f64);
        // A packet jump or a bogus wall-clock step must not drive a pitch correction.
        ((speed - 1.).abs() <= 0.005).then_some(speed)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
#[repr(u32)]
pub(crate) enum State {
    #[default]
    Fixed,
    Master,
    Waiting,
    Tracking,
    Hold,
    Limited,
}

impl State {
    pub fn from_wire(value: u32) -> Self {
        match value {
            1 => Self::Master,
            2 => Self::Waiting,
            3 => Self::Tracking,
            4 => Self::Hold,
            5 => Self::Limited,
            _ => Self::Fixed,
        }
    }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Fixed => "fixed",
            Self::Master => "master",
            Self::Waiting => "waiting",
            Self::Tracking => "tracking",
            Self::Hold => "hold",
            Self::Limited => "limited",
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Reading {
    pub state: State,
    pub delta: i32,
    pub trim: i32,
    pub windows: u64,
    pub src_frames: u64,
    pub src_ticks: u64,
    pub master_delta: u64,
    pub master_hz: u64,
    pub master_ticks: u64,
    pub start_skew: i32,
    pub end_skew: i32,
}

// Only pair observations whose QPC ranges overlap. A packet need not arrive
// on the same event as the master. No communication between audio workers.
#[derive(Default)]
pub(crate) struct Servo {
    anchor: Option<(Point, Point)>,
    last_tick: u64,
    last_pair: u64,
    target: i32,
    estimate: f64,
    slew_remainder: u64,
    min_fill: i64,
    max_fill: i64,
    pub reading: Reading,
}

impl Servo {
    pub fn start(master: bool) -> Self {
        let state = if master {
            State::Master
        } else {
            State::Waiting
        };
        Self {
            reading: Reading {
                state,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    pub fn reset(&mut self) {
        *self = Self::start(self.reading.state == State::Master);
    }

    fn lose_lock(&mut self) {
        self.anchor = None;
        self.target = 0;
        self.estimate = 0.;
        self.reading = Reading {
            state: State::Hold,
            windows: self.reading.windows,
            trim: self.reading.trim,
            ..Default::default()
        };
    }

    pub fn update(
        &mut self,
        source: Option<Point>,
        master: Option<Point>,
        fill: i64,
        rate: u32,
    ) -> i32 {
        if matches!(self.reading.state, State::Master | State::Fixed) {
            return 0;
        }
        // QPC is common to both lanes. The most recent valid packet time
        // keeps a fixed offset between the two clocks out of the slew limit
        // when one reading goes missing.
        let Some(tick) = source
            .into_iter()
            .chain(master)
            .map(|point| point.tick)
            .max()
        else {
            self.lose_lock();
            return self.reading.trim;
        };
        if tick == self.last_tick {
            return self.reading.trim;
        }
        let elapsed = tick.saturating_sub(self.last_tick);
        if self.last_tick != 0 && (elapsed == 0 || elapsed > STALE) {
            self.lose_lock();
        }
        self.last_tick = tick;
        let Some(master) = master else {
            // A missing reference must never turn queue size into a free-running oscillator.
            self.lose_lock();
            return self.slew(elapsed);
        };
        if let Some(source) = source.filter(|s| s.tick.abs_diff(master.tick) <= SKEW && s.tick != 0)
        {
            self.last_pair = master.tick;
            self.measure(source, master, fill, rate);
        } else if master.tick.saturating_sub(self.last_pair) > STALE {
            self.lose_lock();
        }
        self.slew(elapsed)
    }

    fn slew(&mut self, elapsed: u64) -> i32 {
        // Bound motion by elapsed counter ticks despite irregular callbacks.
        let budget = elapsed.min(HZ / 10) * SLEW + self.slew_remainder;
        let step = (budget / HZ) as i32;
        self.slew_remainder = if self.target == self.reading.trim {
            0
        } else {
            budget % HZ
        };
        self.reading.trim += (self.target - self.reading.trim).clamp(-step, step);
        self.reading.trim
    }

    fn measure(&mut self, source: Point, master: Point, fill: i64, rate: u32) {
        let Some((a, b)) = self.anchor else {
            self.anchor = Some((source, master));
            self.min_fill = fill;
            self.max_fill = fill;
            return;
        };
        if source.epoch != a.epoch
            || master.epoch != b.epoch
            || source.tick < a.tick
            || source.position < a.position
            || master.tick < b.tick
            || master.position < b.position
        {
            self.lose_lock();
            return;
        }
        self.min_fill = self.min_fill.min(fill);
        self.max_fill = self.max_fill.max(fill);
        if master.tick - b.tick < WINDOW || source.tick - a.tick < WINDOW {
            return;
        }
        let (Some(input), Some(reference)) = (source.speed(a), master.speed(b)) else {
            self.lose_lock();
            return;
        };
        let relative = (1. - reference / input) * 1e9;
        if relative.abs() > 2_000_000. || rate == 0 {
            self.lose_lock();
            return;
        }
        self.reading.delta = relative.round() as i32;
        if self.reading.state == State::Waiting || self.reading.state == State::Hold {
            self.estimate = relative;
        } else {
            self.estimate += 0.25 * (relative - self.estimate);
            if (relative - self.estimate).abs() < 0.5 {
                self.estimate = relative;
            }
        }
        // Correct only persistent lead/lag. A queue range crossing zero is
        // normal packet batching, not a reason to chase each individual wake.
        let error = self.min_fill.max(0) + self.max_fill.min(0);
        let pull = (error as f64 * 1e9 / (20. * f64::from(rate))).clamp(-200_000., 200_000.);
        let requested = (self.estimate + pull).round() as i32;
        self.target = requested.clamp(-LIMIT_PPB, LIMIT_PPB);
        self.reading.state = if self.target == requested {
            State::Tracking
        } else {
            State::Limited
        };
        // Only bounded intervals are published. Neither absolute device
        // positions nor host uptime are needed to reproduce the rate estimate.
        self.reading.src_frames = source.position - a.position;
        self.reading.src_ticks = source.tick - a.tick;
        self.reading.master_delta = master.position - b.position;
        self.reading.master_hz = master.frequency;
        self.reading.master_ticks = master.tick - b.tick;
        self.reading.start_skew = a.tick.wrapping_sub(b.tick) as i32;
        self.reading.end_skew = source.tick.wrapping_sub(master.tick) as i32;
        self.reading.windows += 1;
        self.anchor = Some((source, master));
        self.min_fill = fill;
        self.max_fill = fill;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(frame: u64, tick: u64, frequency: u64) -> Point {
        Point {
            position: frame,
            tick,
            frequency,
            epoch: 0,
        }
    }

    #[test]
    fn reversed_reference_time_invalidates_the_pair_even_if_input_advances() {
        let mut servo = Servo::start(false);
        let input = |frame, tick| Some(point(frame, tick, 48000));
        let start = 10_000_000;
        servo.update(input(0, start), input(0, start), 0, 48000);
        // Both packet edges are within the skew limit, but the reference
        // moved back one tick. Reject it before subtracting unsigned ticks.
        servo.update(input(480, start + 100_000), input(0, start - 1), 0, 48000);
        assert!(servo.anchor.is_none());
        for n in 2..=202 {
            let next = input(n * 480, start + n * 100_000);
            servo.update(next, next, 0, 48000);
        }
        assert_eq!(servo.reading.state, State::Tracking);
    }

    #[test]
    fn follow_fast_slow_and_changing_clocks_for_a_simulated_hour() {
        // This accelerates only frame counters and the controller. No hardware or PCM.
        for hz in [44100u32, 48000, 96000] {
            let mut servo = Servo::start(false);
            let mut reference = 0u64;
            let mut source = 0u64;
            let mut accumulated = 0.0f64;
            let mut highest = 0.0f64;
            let mut previous = 0;
            for block in 0..360_000u64 {
                let rate = match block / 90000 {
                    0 => 48012,
                    1 => 47988,
                    2 => 48024,
                    _ => 48000,
                };
                let delta = rate * (block + 1) / 100 - rate * block / 100;
                let master_frames = u64::from(hz) / 100;
                let tick = 12345 + block * (HZ / 100);
                // Deliberately use different position units on the render clock.
                let master = point(reference * 8, tick, u64::from(hz) * 8);
                let input = point(source, tick + 1000, 48000);
                let trim = servo.update(Some(input), Some(master), accumulated.round() as i64, hz);
                assert!((trim - previous).abs() <= 1000 && trim.abs() <= LIMIT_PPB);
                previous = trim;
                accumulated += delta as f64 * f64::from(hz) / 48000.
                    * (1. - f64::from(trim) * 1e-9)
                    - master_frames as f64;
                highest = highest.max(accumulated.abs());
                source += delta;
                reference += master_frames;
                if block % 90000 == 89999 {
                    // Quantization floor: one source frame plus one rounded graph frame.
                    assert!(
                        accumulated.abs() < 1. + f64::from(hz) / 48000.,
                        "graph={hz} error={accumulated}"
                    );
                }
            }
            println!(
                "graph_hz={hz} span_s=3600 peak_error_frames={highest:.3} final_error={accumulated:.3}"
            );
            assert!(highest < f64::from(hz) * 0.006);
            assert!(servo.reading.windows > 1700);
        }
    }

    #[test]
    fn stale_reference_loses_lock_and_reacquires_without_a_phase_step() {
        let mut servo = Servo::start(false);
        for i in 0..=300_u64 {
            let at = 50_000 + i * 100000;
            servo.update(
                Some(point(i * 480 + i / 10, at, 48000)),
                Some(point(i * 480, at, 48000)),
                0,
                48000,
            );
        }
        assert_eq!(servo.reading.state, State::Tracking);
        assert_eq!(servo.reading.windows, 1);
        assert!(servo.reading.trim > 0);
        let base = servo.reading.trim;
        for i in 301..=330_u64 {
            let at = 50_000 + i * 100000;
            servo.update(None, Some(point(i * 480, at, 48000)), 2000, 48000);
        }
        assert!(servo.reading.trim >= base);
        for i in 331..=680_u64 {
            let at = 50_000 + i * 100000;
            servo.update(None, Some(point(i * 480, at, 48000)), 2000, 48000);
        }
        assert_eq!(servo.reading.trim, 0);
        assert_eq!(servo.reading.src_frames, 0);
        assert_eq!(servo.reading.state, State::Hold);
        for i in 681..=881_u64 {
            let at = 50_000 + i * 100000;
            servo.update(
                Some(point(i * 480, at, 48000)),
                Some(point(i * 480, at, 48000)),
                0,
                48000,
            );
        }
        assert_eq!(servo.reading.windows, 2);
        assert_eq!(servo.reading.state, State::Tracking);
        assert_eq!(servo.reading.trim, 0);
    }

    #[test]
    fn paired_window_preserves_end_skews_and_non_frame_clock_units() {
        let mut servo = Servo::start(false);
        let mut last = 0;
        for n in 0..=201_u64 {
            let stamp = 100000 + n * 100000;
            let source = point(n * 441, stamp + 25000 - n * 10, 44100);
            let master = point(480 * n * 8, stamp, 48000 * 8);
            last = servo.update(Some(source), Some(master), 0, 48000);
        }
        let sample = servo.reading;
        assert_eq!(sample.windows, 1);
        assert_eq!(
            (sample.src_frames, sample.src_ticks),
            (201 * 441, 201 * 99990)
        );
        assert_eq!(
            (sample.master_delta, sample.master_hz, sample.master_ticks),
            (201 * 480 * 8, 384000, 201 * 100000)
        );
        assert_eq!(sample.start_skew, 25000);
        assert_eq!(sample.end_skew, 22990);
        assert_eq!(sample.delta, 100000);
        // The final packet spans 99,990 QPC units. Round toward zero,
        // carrying its fractional allowance into the next callback.
        assert_eq!(last, 999);
        let mut next = point(0, 21_000_000, 44100);
        next.epoch = 1;
        servo.update(Some(next), Some(point(0, 21_000_000, 384000)), 0, 48000);
        assert_eq!(servo.reading.state, State::Hold);
        assert_eq!(servo.reading.master_ticks, 0);
    }

    #[test]
    fn hardware_reference_is_bounded_under_timestamp_errors_and_missing_packets() {
        let mut servo = Servo::start(false);
        let mut previous = 0;
        for n in 0..=500_u64 {
            let time = 100001 + n * 100000;
            let render = point(n * 441, time, 44100);
            let source = point(n * 960 + n * 144 / 100, time + 50000, 96000);
            let trim = servo.update(Some(source), Some(render), 200000, 44100);
            assert!((trim - previous).abs() <= 1000);
            previous = trim;
        }
        assert_eq!(servo.reading.state, State::Limited);
        assert_eq!(servo.target, LIMIT_PPB);
        let mut pos = 500 * 960 + 720;
        for n in 501..=900 {
            pos += 960;
            let after = servo.update(
                Some(point(pos, 150001 + n * 100000, 96000)),
                None,
                9999999,
                44100,
            );
            assert!((after - previous).abs() <= 1000);
            previous = after;
        }
        assert_eq!((servo.reading.state, servo.reading.trim), (State::Hold, 0));
        servo.reset();
        for i in 0..=200u64 {
            let t = 1 + i * 100000;
            let src = point(i * 480, t, 48000);
            let reference = point(i * 480, t + HZ / 4, 48000);
            servo.update(Some(src), Some(reference), 0, 48000);
        }
        assert_eq!(servo.reading.windows, 0);
        assert_eq!(servo.reading.trim, 0);
    }

    #[test]
    fn no_clock_outliers_resets_and_queue_bursts_have_distinct_effects() {
        let mut servo = Servo::start(false);
        let sample = |i: u64| Some(point(i * 480, 1 + i * 100000, 48000));
        for i in 0..=200 {
            servo.update(
                sample(i),
                sample(i),
                if i % 2 == 0 { 480 } else { 0 },
                48000,
            );
        }
        assert_eq!(servo.reading.state, State::Tracking);
        assert_eq!(servo.target, 0);
        for i in 201..=601 {
            servo.update(sample(i), sample(i), 100, 48000);
        }
        assert!(servo.reading.trim > 0);
        for i in 602..=820 {
            servo.update(None, sample(i), 0, 48000);
        }
        assert_eq!(servo.reading.state, State::Hold);
        assert_eq!(servo.reading.trim, 0);
        servo.reset();
        for i in 0..=200 {
            servo.update(
                Some(point(i * 520, i * 100000 + 1, 48000)),
                sample(i),
                0,
                48000,
            );
        }
        assert_eq!(servo.reading.state, State::Hold);
        servo.reset();
        for i in 0..=200 {
            servo.update(sample(i), sample(i), -900, 48000);
        }
        assert!(servo.target < 0);
        let mut replacement = sample(201).unwrap();
        replacement.epoch = 1;
        servo.update(Some(replacement), sample(201), 0, 48000);
        assert_eq!(servo.reading.state, State::Hold);
        let mut reference = Servo::start(true);
        assert_eq!(reference.update(sample(0), sample(1), 128, 48000), 0);
    }
}
