//! Causal conversion to a common engine clock. Build filter tables before stream start.
use crate::graph::Invalid;
use std::f64::consts::PI;

type Frame = [f32; 2];
const SUPPORT: u64 = 32;
const PHASE_LIMIT: u64 = 256;
const BILLION: u64 = 1_000_000_000;
pub(crate) const LIMIT_PPB: i32 = 1_000_000;

pub(crate) fn supported(rate: u32) -> bool {
    (8_000..=192_000).contains(&rate)
}

/// The m-th output samples source time ((m+1) - span) / target, in seconds.
/// All lanes use this same timeline, even a lane that only needs a delay.
pub(crate) fn common_delay(rates: &[u32], target: u32) -> Result<usize, Invalid> {
    let slowest = *rates.iter().min().ok_or(Invalid::InvalidPort)?;
    if target == 0 || slowest == 0 {
        return Err(Invalid::Size);
    }
    if rates.iter().all(|&hz| hz == target) {
        return Ok(0);
    }
    if !supported(target) || !rates.iter().copied().all(supported) {
        return Err(Invalid::Size);
    }
    Ok((SUPPORT * u64::from(target)).div_ceil(u64::from(slowest.min(target))) as usize - 1)
}

#[derive(Default)]
pub(crate) enum Converter {
    #[default]
    Direct,
    Delay {
        buffer: Vec<Frame>,
        index: usize,
    },
    Filter(Polyphase),
}

impl Converter {
    pub(crate) fn prepare(source: u32, target: u32, delay: usize) -> Self {
        Self::lane(source, target, delay, false)
    }

    pub(crate) fn lane(source: u32, target: u32, delay: usize, adjustable: bool) -> Self {
        if source != target || adjustable {
            return Self::Filter(Polyphase::prepare(
                source.into(),
                target.into(),
                delay,
                adjustable,
            ));
        }
        if delay == 0 {
            Self::Direct
        } else {
            Self::Delay {
                buffer: vec![[0.; 2]; delay],
                index: 0,
            }
        }
    }

    pub(crate) fn push(&mut self, input: Frame, mut emit: impl FnMut(Frame)) {
        match self {
            Self::Direct => emit(input),
            Self::Delay { buffer, index } => {
                emit(std::mem::replace(&mut buffer[*index], input));
                *index += 1;
                if *index == buffer.len() {
                    *index = 0;
                }
            }
            Self::Filter(filter) => filter.push(input, emit),
        }
    }

    /// A faster source emits fewer graph frames. Keep history and residual phase
    /// intact: changing the numerator never jumps the source timeline.
    pub(crate) fn steer(&mut self, ppb: i32) {
        if let Self::Filter(filter) = self {
            filter.step = filter.nominal
                * (BILLION as i64 - i64::from(ppb.clamp(-LIMIT_PPB, LIMIT_PPB))) as u64;
        }
    }

    pub(crate) fn reset(&mut self) {
        match self {
            Self::Direct => {}
            Self::Delay { buffer, index } => {
                buffer.fill([0.; 2]);
                *index = 0;
            }
            Self::Filter(filter) => {
                filter.history.fill([0.; 2]);
                filter.index = 0;
                filter.phase = 0;
                filter.step = filter.nominal * BILLION;
            }
        }
    }
}

pub(crate) struct Polyphase {
    source: u64,
    nominal: u64,
    step: u64,
    phase: u64,
    rows: u64,
    taps: usize,
    kernel: Vec<f32>,
    history: Vec<Frame>,
    index: usize,
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

impl Polyphase {
    fn prepare(source: u64, target: u64, delay: usize, adjustable: bool) -> Self {
        // Short rational cycles get an exact row per phase. Other ratios
        // interpolate adjacent rows, including a guard row for phase one.
        let rows = if adjustable {
            PHASE_LIMIT
        } else {
            (target / gcd(source, target)).min(PHASE_LIMIT)
        };
        let span = (delay as u64 + 1) * source;
        let taps = 2 * span.div_ceil(target) as usize;
        let half = span as f64 / target as f64;
        let cutoff = 0.915 * (target as f64 / source as f64).min(1.);
        let mut kernel = vec![0.; taps * (rows + 1) as usize];
        for (phase, row) in kernel.chunks_exact_mut(taps).enumerate() {
            let center = half - 1. + phase as f64 / rows as f64;
            let mut sum = 0.;
            for (i, coefficient) in row.iter_mut().enumerate() {
                let x = i as f64 - center;
                if x.abs() >= half {
                    continue;
                }
                let w = PI * x / half;
                let window = 0.42 + 0.5 * w.cos() + 0.08 * (2. * w).cos();
                let t = PI * cutoff * x;
                let v = window * if t == 0. { 1. } else { t.sin() / t };
                sum += v;
                *coefficient = v as f32;
            }
            for c in row {
                *c /= sum as f32;
            }
        }
        Self {
            source: source * BILLION,
            nominal: target,
            step: target * BILLION,
            rows,
            taps,
            kernel,
            phase: 0,
            index: 0,
            history: vec![[0.; 2]; taps * 2],
        }
    }

    fn push(&mut self, input: Frame, mut emit: impl FnMut(Frame)) {
        // Mirrored samples avoid modulus inside the convolution.
        if self.index == 0 {
            self.index = self.taps;
        }
        self.index -= 1;
        self.history[self.index] = input;
        self.history[self.index + self.taps] = input;
        // source, step <= 192000 * 1.001e9. Multiplication by 256 rows
        // stays below 2^56. After subtracting source, the residue is < step.
        self.phase += self.step;
        while self.phase >= self.source {
            self.phase -= self.source;
            let scaled = self.phase * self.rows;
            let offset = (scaled / self.step) as usize * self.taps;
            let frac = scaled % self.step;
            let samples = &self.history[self.index..self.index + self.taps];
            let row = &self.kernel[offset..offset + self.taps];
            let mut pair = [0.; 2];
            if frac == 0 {
                for (&[l, r], &w) in samples.iter().zip(row) {
                    pair[0] += l * w;
                    pair[1] += r * w;
                }
            } else {
                let mix = frac as f32 / self.step as f32;
                let next = &self.kernel[offset + self.taps..offset + 2 * self.taps];
                for ((&[l, r], &a), &b) in samples.iter().zip(row).zip(next) {
                    let w = a + mix * (b - a);
                    pair[0] += l * w;
                    pair[1] += r * w;
                }
            }
            emit(pair);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_ratio_keeps_phase_history_and_frame_count() {
        for (src, dst) in [
            (48000, 48000),
            (44100, 48000),
            (48000, 44100),
            (192000, 8000),
            (8000, 192000),
        ] {
            let delay = common_delay(&[src, dst], dst).unwrap().max(31);
            let mut cv = Converter::lane(src, dst, delay, true);
            let mut ticks = 0_u64;
            let mut count = 0_u64;
            for i in 0..10000 {
                let trim = (i % 201 - 100) * 11000;
                cv.steer(trim);
                ticks += u64::from(dst)
                    * (BILLION as i64 - i64::from(trim.clamp(-LIMIT_PPB, LIMIT_PPB))) as u64;
                cv.push([0.125, -0.25], |pair| {
                    if count > delay as u64 * 2 + 64 {
                        assert!((pair[0] - 0.125).abs() < 0.000005);
                        assert_eq!(pair[0] * -2., pair[1]);
                    }
                    count += 1;
                });
                assert_eq!(count, ticks / (u64::from(src) * BILLION));
            }
            cv.reset();
            if let Converter::Filter(f) = cv {
                assert_eq!(f.phase, 0);
                assert_eq!(f.step, u64::from(dst) * BILLION);
                assert!(f.history.iter().all(|pair| *pair == [0.; 2]));
            } else {
                panic!("Expected an adjustable lane");
            }
        }
    }

    #[test]
    fn exact_counts_across_packet_tails_and_fractional_phases() {
        for (src, dst) in [
            (44100, 48000),
            (48000, 44100),
            (96000, 48000),
            (192000, 44100),
            (44100, 192000),
            (8000, 48000),
            (48000, 8000),
            (47999, 48000),
        ] {
            let delay = common_delay(&[src, dst], dst).unwrap();
            let mut cv = Converter::prepare(src, dst, delay);
            let mut total = 0;
            for n in 1..=src {
                cv.push([0.5, -0.25], |pair| {
                    if total > delay * 2 + 2 {
                        assert!((pair[0] - 0.5).abs() < 0.00001);
                        assert_eq!(pair[0] * -0.5, pair[1]);
                    }
                    total += 1;
                });
                assert_eq!(total as u64, u64::from(n) * u64::from(dst) / u64::from(src));
            }
            cv.reset();
            cv.push([0.; 2], |pair| assert_eq!(pair, [0.; 2]));
        }
        assert_eq!(common_delay(&[48000; 128], 48000).unwrap(), 0);
        assert!(common_delay(&[0], 48000).is_err());
        assert!(common_delay(&[48000], 0).is_err());
        assert!(common_delay(&[192001], 48000).is_err());
    }

    #[test]
    fn analyze_tone_response_and_delay_against_the_output_clock() {
        for (src, dst, hz, reject) in [
            (44100, 48000, 1000., false),
            (44100, 48000, 18000., false),
            (48000, 44100, 1000., false),
            (96000, 48000, 18000., false),
            (96000, 48000, 27000., true),
            (192000, 44100, 50000., true),
            (48000, 16000, 13000., true),
            (47999, 48000, 1000., false),
        ] {
            let delay = common_delay(&[src, dst], dst).unwrap();
            let mut cv = Converter::prepare(src, dst, delay);
            let mut count = 0usize;
            let mut residual = 0.0_f64;
            let mut peak = 0.0_f64;
            for i in 0..src / 5 {
                let sample = (2. * PI * hz * i as f64 / f64::from(src)).sin() as f32;
                cv.push([sample, 0.], |[left, right]| {
                    assert_eq!(right, 0.);
                    if count > delay * 2 + 4 {
                        let reference = if reject {
                            0.
                        } else {
                            (2. * PI * hz * (count - delay) as f64 / f64::from(dst)).sin()
                        };
                        let error = f64::from(left) - reference;
                        residual += error * error;
                        peak = peak.max(error.abs());
                    }
                    count += 1;
                });
            }
            let rms = (residual / (count - delay * 2 - 5) as f64).sqrt();
            println!(
                "{src}->{dst} hz={hz} stop={reject} rms={rms:.8} peak={peak:.8} delay={delay}"
            );
            assert!(rms < 0.0002 && peak < 0.0005);
        }
    }
}
