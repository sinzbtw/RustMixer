//! Stage 1 bounded, single-thread FIFOs for the shared WASAPI event loop.
use crate::graph::{Invalid, Plan, SendLevel};
use crate::resample::{Converter, common_delay};
use crate::strip::Strip;
use std::collections::VecDeque;

pub const BLOCK: usize = 128;
pub const STEREO: usize = 2;

struct Port {
    fifo: VecDeque<[f32; 2]>,
    capacity: usize,
    converter: Converter,
    samples: [[f32; STEREO]; BLOCK],
    input_peak: f32,
    running: bool,
}

#[derive(Default, Clone)]
struct SendRamp {
    current: [f32; 4],
    target: [f32; 4],
    ramp: usize,
    step: [f32; 4],
}

#[derive(Default, Debug, PartialEq, Clone, Copy)]
pub struct Metrics {
    pub missed: u64,
    pub discarded: u64,
    pub clipped: u64,
    pub invalid: u64,
    pub peak: f32,
}

/// The rate master is prepared with the group, before the event worker starts.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ClockMode {
    Fixed,
    FirstInput,
    Playback,
}

#[derive(Clone, Copy)]
struct Master {
    current: f32,
    target: f32,
    step: f32,
    remaining: usize,
}

impl Master {
    fn set(&mut self, strip: Strip, ramp: usize) {
        let target = if strip.muted() {
            0.
        } else {
            strip.gain() as f32 / 1000.
        };
        if self.target != target {
            self.target = target;
            self.step = (target - self.current) / ramp as f32;
            self.remaining = ramp;
        }
    }

    #[inline]
    fn advance(&mut self) -> f32 {
        if self.remaining > 0 {
            self.remaining -= 1;
            if self.remaining == 0 {
                self.current = self.target;
            } else {
                self.current += self.step;
            }
        }
        self.current
    }
}

/// Destination storage can change independently of the input FIFOs and clocks.
pub(crate) struct Rows {
    masters: Vec<Master>,
    // Bus-major sends share one captured quantum and one compiled summing kernel.
    sends: Vec<SendRamp>,
    peaks: Vec<f32>,
}

impl Rows {
    pub fn prepare(width: usize, buses: usize) -> Result<Self, Invalid> {
        let count = width.checked_mul(buses).ok_or(Invalid::Size)?;
        let mut ramps = Vec::new();
        ramps.try_reserve_exact(count).map_err(|_| Invalid::Size)?;
        ramps.resize(count, SendRamp::default());
        Ok(Self {
            sends: ramps,
            masters: vec![
                Master {
                    current: 1.,
                    target: 1.,
                    step: 0.,
                    remaining: 0
                };
                buses
            ],
            peaks: vec![0.; buses],
        })
    }

    /// Preserve the exact phase of every surviving ramp.
    pub fn install(&mut self, prepared: &mut Self, from: &[Option<usize>], width: usize) {
        for (new, old) in from.iter().enumerate() {
            if let Some(old) = *old {
                prepared.masters[new] = self.masters[old];
                prepared.sends[new * width..(new + 1) * width]
                    .clone_from_slice(&self.sends[old * width..(old + 1) * width]);
            }
        }
        std::mem::swap(self, prepared);
    }
}

pub struct Mixer {
    pub(crate) routing: crate::patch::Program,
    pub(crate) rows: Rows,
    ports: Vec<Port>,
    plan: Plan,
    block: Vec<f32>,
    pub conversion_delay: usize,
    pub stats: Metrics,
}

fn clean(v: f32, invalid: &mut u64) -> f32 {
    if v.is_finite() {
        v
    } else {
        *invalid += 1;
        0.
    }
}

impl Mixer {
    pub fn ready_frames(&self) -> usize {
        self.ports
            .iter()
            .map(|p| p.fifo.len())
            .min()
            .unwrap_or_default()
    }

    /// Compile one stereo bus. Each source has two independent planar sends.
    pub fn prepare(capacities: &[usize]) -> Result<Self, Invalid> {
        Self::with_buses(capacities, 1)
    }

    pub fn with_buses(capacities: &[usize], buses: usize) -> Result<Self, Invalid> {
        if buses == 0 || capacities.is_empty() || capacities.contains(&0) {
            return Err(Invalid::InvalidPort);
        }
        let rows = Rows::prepare(capacities.len(), buses)?;
        let inputs = capacities.len().checked_mul(STEREO).ok_or(Invalid::Size)?;
        let sends: Vec<_> = (0..inputs)
            .map(|i| SendLevel {
                from: i,
                to: inputs + i % STEREO,
                gain: 1.,
            })
            .collect();
        let plan = Plan::compile(inputs, STEREO, BLOCK, &sends)?;
        let mut ports = Vec::with_capacity(capacities.len());
        for &capacity in capacities {
            let mut fifo = VecDeque::new();
            fifo.try_reserve_exact(capacity)
                .map_err(|_| Invalid::Size)?;
            ports.push(Port {
                fifo,
                capacity,
                converter: Converter::Direct,
                samples: [[0.; STEREO]; BLOCK],
                input_peak: 0.,
                running: false,
            });
        }
        Ok(Self {
            ports,
            rows,
            routing: crate::patch::Program::default(),
            plan,
            block: vec![0.; inputs * BLOCK],
            conversion_delay: 0,
            stats: Metrics::default(),
        })
    }
    /// Capacities are in output frames. Coefficients and history stay off the worker's heap.
    pub fn with_rates(
        capacities: &[usize],
        buses: usize,
        rates: &[u32],
        target: u32,
    ) -> Result<Self, Invalid> {
        Self::with_clocks(capacities, buses, rates, target, ClockMode::Fixed)
    }

    pub fn with_clocks(
        capacities: &[usize],
        buses: usize,
        rates: &[u32],
        target: u32,
        mode: ClockMode,
    ) -> Result<Self, Invalid> {
        if capacities.len() != rates.len() {
            return Err(Invalid::Size);
        }
        let mut delay = common_delay(rates, target)?;
        if mode != ClockMode::Fixed {
            if !crate::resample::supported(target)
                || !rates.iter().copied().all(crate::resample::supported)
            {
                return Err(Invalid::Size);
            }
            delay = delay.max(31);
        }
        let mut mixer = Self::with_buses(capacities, buses)?;
        for (index, (port, &rate)) in mixer.ports.iter_mut().zip(rates).enumerate() {
            let slave = match mode {
                ClockMode::FirstInput => index != 0,
                ClockMode::Playback => true,
                ClockMode::Fixed => false,
            };
            port.converter = if slave {
                Converter::lane(rate, target, delay, true)
            } else {
                Converter::prepare(rate, target, delay)
            };
        }
        mixer.conversion_delay = delay;
        Ok(mixer)
    }

    pub(crate) fn steer(&mut self, index: usize, ppb: i32) {
        self.ports[index].converter.steer(ppb);
    }

    pub(crate) fn discontinuity(&mut self, index: usize) {
        let port = &mut self.ports[index];
        port.converter.reset();
        self.stats.discarded += port.fifo.len() as u64;
        port.fifo.clear();
    }

    pub fn queued(&self, index: usize) -> usize {
        self.ports[index].fifo.len()
    }

    pub fn set_gain(&mut self, index: usize, gain: f32, transition: usize) -> Result<(), Invalid> {
        if !gain.is_finite() || !(0.0..=1.).contains(&gain) || transition == 0 {
            return Err(Invalid::InvalidGain);
        }
        if index >= self.ports.len() {
            return Err(Invalid::InvalidPort);
        }
        self.set_matrix(index, [gain, 0., 0., gain], transition)
    }

    pub fn input_peak(&self, port: usize) -> f32 {
        self.ports[port].input_peak
    }

    /// A complete revision contains bus-major sends followed by all masters.
    pub fn apply_mix(&mut self, levels: &[u32], ramp: usize) -> Result<(), Invalid> {
        if levels.len() != self.rows.sends.len() + self.rows.masters.len() {
            return Err(Invalid::Size);
        }
        let (sends, masters) = levels.split_at(self.rows.sends.len());
        if masters
            .iter()
            .any(|&word| Strip::from_master(word).is_none())
        {
            return Err(Invalid::InvalidGain);
        }
        self.apply_strips(sends, ramp)?;
        for (master, &word) in self.rows.masters.iter_mut().zip(masters) {
            master.set(Strip::from_master(word).unwrap(), ramp);
        }
        Ok(())
    }

    /// Validate every bus before publishing any target. Solo gates only its bus.
    pub fn apply_strips(&mut self, levels: &[u32], ramp: usize) -> Result<(), Invalid> {
        if levels.len() != self.rows.sends.len() || ramp == 0 {
            return Err(Invalid::Size);
        }
        if levels.iter().any(|&word| Strip::from_word(word).is_none()) {
            return Err(Invalid::InvalidGain);
        }
        let width = self.ports.len();
        for (bus, words) in levels.chunks_exact(width).enumerate() {
            let any_solo = words.iter().any(|&w| Strip::from_word(w).unwrap().solo());
            for (port, &word) in words.iter().enumerate() {
                let state = Strip::from_word(word).unwrap();
                self.set_matrix(bus * width + port, state.coefficients(any_solo), ramp)?;
            }
        }
        Ok(())
    }

    pub fn bus_peaks(&self) -> &[f32] {
        &self.rows.peaks
    }

    fn set_matrix(
        &mut self,
        index: usize,
        target: [f32; 4],
        transition: usize,
    ) -> Result<(), Invalid> {
        let p = self.rows.sends.get_mut(index).ok_or(Invalid::InvalidPort)?;
        if target != p.target {
            p.target = target;
            p.ramp = transition;
            p.step = std::array::from_fn(|i| (target[i] - p.current[i]) / transition as f32);
        }
        Ok(())
    }

    /// None denotes the Windows SILENT flag. No attempt to read uninitialized PCM.
    pub fn enqueue(
        &mut self,
        index: usize,
        samples: Option<&[f32]>,
        channels: usize,
        frames: usize,
    ) -> Result<(), Invalid> {
        if !(1..=2).contains(&channels)
            || samples.is_some_and(|data| frames.checked_mul(channels) != Some(data.len()))
        {
            return Err(Invalid::Size);
        }
        let port = self.ports.get_mut(index).ok_or(Invalid::InvalidPort)?;
        for i in 0..frames {
            let frame = if let Some(data) = samples {
                let l = clean(data[i * channels], &mut self.stats.invalid);
                let r = if channels == 1 {
                    l
                } else {
                    clean(data[i * channels + 1], &mut self.stats.invalid)
                };
                [l, r]
            } else {
                [0.; 2]
            };
            port.converter.push(frame, |converted| {
                if port.fifo.len() == port.capacity {
                    port.fifo.pop_front();
                    self.stats.discarded += 1;
                }
                port.fifo.push_back(converted);
            });
        }
        Ok(())
    }

    /// Render complete frames. Partial quanta are mixed without rounding the stream up.
    pub fn render(&mut self, destination: &mut [f32]) -> Result<(), Invalid> {
        self.render_bus(destination, 0)
    }

    /// Select one output without advancing input queues a second time.
    pub fn render_bus(&mut self, destination: &mut [f32], bus: usize) -> Result<(), Invalid> {
        if bus >= self.rows.peaks.len() {
            return Err(Invalid::InvalidPort);
        }
        self.render_interleaved(destination, Some(bus))
    }

    /// Interleave all buses by frame (main L/R, aux 1 L/R, ...).
    pub fn render_all(&mut self, destination: &mut [f32]) -> Result<(), Invalid> {
        self.render_interleaved(destination, None)
    }

    fn render_interleaved(
        &mut self,
        destination: &mut [f32],
        selected: Option<usize>,
    ) -> Result<(), Invalid> {
        let stride = if selected.is_some() {
            STEREO
        } else {
            self.rows.peaks.len() * STEREO
        };
        if !destination.len().is_multiple_of(stride) {
            return Err(Invalid::Size);
        }
        self.stats.peak = 0.;
        self.rows.peaks.fill(0.);
        for port in &mut self.ports {
            port.input_peak = 0.;
        }
        for chunk in destination.chunks_mut(BLOCK * stride) {
            let frames = chunk.len() / stride;
            for p in &mut self.ports {
                for sample in &mut p.samples[..frames] {
                    let [l, r] = match p.fifo.pop_front() {
                        Some(pair) => {
                            p.running = true;
                            pair
                        }
                        None => {
                            if p.running {
                                self.stats.missed += 1;
                            }
                            [0., 0.]
                        }
                    };
                    p.input_peak = p.input_peak.max(l.abs()).max(r.abs());
                    *sample = [l, r];
                }
            }
            let width = self.ports.len();
            for index in 0..self.rows.peaks.len() {
                let bus = self.routing.order.get(index).copied().unwrap_or(index);
                let sends = &mut self.rows.sends[bus * width..(bus + 1) * width];
                let mut active = false;
                for ((port, send), lanes) in self
                    .ports
                    .iter()
                    .zip(sends)
                    .zip(self.block.as_chunks_mut::<{ STEREO * BLOCK }>().0)
                {
                    if send.ramp == 0 && send.current == [0.; 4] {
                        continue;
                    }
                    active = true;
                    if frames < BLOCK {
                        lanes.fill(0.);
                    }
                    for (i, &[l, r]) in port.samples[..frames].iter().enumerate() {
                        if send.ramp != 0 {
                            send.ramp -= 1;
                            if send.ramp == 0 {
                                send.current = send.target;
                            } else {
                                for (current, step) in send.current.iter_mut().zip(send.step) {
                                    *current += step;
                                }
                            }
                        }
                        let [ll, rl, lr, rr] = send.current;
                        lanes[i] = l * ll + r * rl;
                        lanes[BLOCK + i] = l * lr + r * rr;
                    }
                }
                let offset = match selected {
                    None => Some(bus * STEREO),
                    Some(index) => (bus == index).then_some(0),
                };
                let master = &mut self.rows.masters[bus];
                let linked = self.routing.incoming(bus);
                if !active && !linked {
                    if let Some(cache) = self.routing.output(bus) {
                        cache[..frames].fill([0.; STEREO]);
                    }
                    // A muted send row can be re-enabled mid-fade.
                    for _ in 0..frames.min(master.remaining) {
                        master.advance();
                    }
                    if let Some(offset) = offset {
                        for frame in chunk.chunks_exact_mut(stride) {
                            frame[offset..offset + STEREO].fill(0.);
                        }
                    }
                    continue;
                }
                let mixed = self.plan.process(&self.block)?;
                for (i, frame) in chunk.chunks_exact_mut(stride).enumerate() {
                    let gain = master.advance();
                    let upstream = if linked {
                        self.routing.sum(bus, i)
                    } else {
                        [0.; STEREO]
                    };
                    for (ch, contribution) in upstream.into_iter().enumerate() {
                        let sample = clean(
                            (mixed[ch * BLOCK + i] + contribution) * gain,
                            &mut self.stats.invalid,
                        );
                        if let Some(cache) = self.routing.output(bus) {
                            cache[i][ch] = sample;
                        }
                        self.rows.peaks[bus] = self.rows.peaks[bus].max(sample.abs());
                        self.stats.clipped += u64::from(sample.abs() > 1.);
                        if let Some(offset) = offset {
                            frame[offset + ch] = sample.clamp(-1., 1.);
                        }
                    }
                }
                // Inactive lanes must start silent when the next bus reuses the plan.
                self.block.fill(0.);
            }
            self.routing.advance(frames);
        }
        self.stats.peak = self.rows.peaks[0];
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn analysis_preserves_the_early_packet_until_its_peer_arrives() {
        let mut mix = Mixer::prepare(&[960, 960]).unwrap();
        mix.set_gain(0, 0.5, 1).unwrap();
        mix.set_gain(1, 0.5, 1).unwrap();
        let mut samples = [0.; 960];
        for (early, late) in [(0, 1), (1, 0), (0, 1)] {
            mix.enqueue(early, Some(&[0.25; 480]), 1, 480).unwrap();
            assert_eq!(mix.ready_frames(), 0);
            mix.enqueue(late, Some(&[0.5; 480]), 1, 480).unwrap();
            assert_eq!(mix.ready_frames(), 480);
            mix.render(&mut samples).unwrap();
            assert_eq!(samples, [0.375; 960]);
        }
        assert_eq!(mix.stats.missed + mix.stats.discarded, 0);
    }
    #[test]
    fn capture_buffers_and_gain_changes_preserve_stereo() {
        let mut m = Mixer::prepare(&[256, 256]).unwrap();
        m.set_gain(0, 1., 1).unwrap();
        m.set_gain(1, 0.5, 1).unwrap();
        m.enqueue(0, Some(&[0.5, -0.25, 0., 0.25]), 2, 2).unwrap();
        m.enqueue(1, Some(&[0.25, 0.5]), 1, 2).unwrap();
        let mut out = [0.; 4];
        m.render(&mut out).unwrap();
        assert_eq!(out, [0.625, -0.125, 0.25, 0.5]);
        m.enqueue(0, Some(&[1.; 2]), 1, 2).unwrap();
        m.enqueue(1, None, 1, 2).unwrap();
        m.set_gain(0, 0., 2).unwrap();
        m.render(&mut out).unwrap();
        assert_eq!(out, [0.5, 0.5, 0., 0.]);
        assert_eq!(m.stats.missed, 0);
    }

    #[test]
    fn overload_and_xrun_are_counted_without_old_pcm() {
        let mut m = Mixer::prepare(&[2]).unwrap();
        m.set_gain(0, 1., 1).unwrap();
        m.enqueue(0, Some(&[0.1, f32::NAN, -1.5]), 1, 3).unwrap();
        let mut out = [2.; 6];
        m.render(&mut out).unwrap();
        assert_eq!(out, [0., 0., -1., -1., 0., 0.]);
        assert_eq!(
            m.stats,
            Metrics {
                missed: 1,
                discarded: 1,
                clipped: 2,
                invalid: 1,
                peak: 1.5
            }
        );
        assert_eq!(m.queued(0), 0);
        assert!(m.set_gain(0, f32::NAN, 10).is_err());
        assert!(m.enqueue(0, Some(&[]), 2, 1).is_err());
    }

    #[test]
    fn strips_keep_routes_and_faders_independent_during_solo_and_mute() {
        use crate::strip::Edit::*;
        let mut m = Mixer::prepare(&[8, 8]).unwrap();
        let a = Strip::new(500).unwrap();
        let b = Strip::new(1000).unwrap();
        let mut render = |first: Strip, second: Strip| {
            m.apply_strips(&[first.word(), second.word()], 1).unwrap();
            m.enqueue(0, Some(&[0.5, -0.25]), 2, 1).unwrap();
            m.enqueue(1, Some(&[0.25]), 1, 1).unwrap();
            let mut result = [0.; 2];
            m.render(&mut result).unwrap();
            assert_eq!(m.input_peak(0), 0.5);
            result
        };
        assert_eq!(render(a, b), [0.5, 0.125]);
        let solo = a.edit(Solo(true)).unwrap();
        assert_eq!(render(solo, b), [0.25, -0.125]);
        let muted = solo.edit(Mute(true)).unwrap();
        assert_eq!(render(muted, b), [0., 0.]);
        let restored = muted.edit(Fader(750)).unwrap().edit(Mute(false)).unwrap();
        assert_eq!(render(restored, b), [0.375, -0.1875]);
        let swap = [false, true, true, false]
            .into_iter()
            .enumerate()
            .fold(solo, |s, (i, on)| s.edit(Route(i as u32, on)).unwrap());
        assert_eq!(render(swap, b), [-0.125, 0.25]);
        assert_eq!(render(swap.edit(Balance(1000)).unwrap(), b), [-0.125, 0.]);
        assert_eq!(render(swap.edit(Invert(true)).unwrap(), b), [0.125, -0.25]);
        assert_eq!(render(solo, b.edit(Solo(true)).unwrap()), [0.5, 0.125]);
    }

    #[test]
    fn all_sixteen_stereo_routes_follow_output_row_order() {
        use crate::strip::Edit::{Balance, Route};
        let mut mixer = Mixer::prepare(&[8]).unwrap();
        let mut state = Strip::new(1000).unwrap();
        for change in 0..1000 {
            let mask = change % 16;
            for crosspoint in 0..4 {
                state = state
                    .edit(Route(crosspoint, mask & (1 << crosspoint) != 0))
                    .unwrap();
            }
            let balance = [-1000, 0, 1000][change as usize % 3];
            state = state.edit(Balance(balance)).unwrap();
            mixer.apply_strips(&[state.word()], 2).unwrap();
            mixer
                .enqueue(0, Some(&[0.25, -0.125, 0.25, -0.125]), 2, 2)
                .unwrap();
            let mut pair = [0.; 4];
            mixer.render(&mut pair).unwrap();
            let left = if balance == 1000 { 0. } else { 0.25 };
            let right = if balance == -1000 { 0. } else { -0.125 };
            assert_eq!(
                pair[2],
                left * (mask & 1) as f32 + right * ((mask >> 1) & 1) as f32
            );
            assert_eq!(
                pair[3],
                left * ((mask >> 2) & 1) as f32 + right * ((mask >> 3) & 1) as f32
            );
        }
        assert_eq!(mixer.stats.missed + mixer.stats.discarded, 0);
    }

    #[test]
    fn taps_are_independent_and_respect_mute_solo_balance_and_polarity() {
        use crate::strip::Edit::*;
        let mut mixer = Mixer::prepare(&[4]).unwrap();
        let mut strip = Strip::new(500)
            .unwrap()
            .edit(Invert(true))
            .unwrap()
            .edit(Balance(500))
            .unwrap();
        for cell in 0..4 {
            strip = strip.edit(Route(cell, true)).unwrap();
        }
        for mask in 0..16 {
            for cell in 0..4 {
                strip = strip.edit(PreFader(cell, mask & (1 << cell) != 0)).unwrap();
            }
            let mut frame = |state: Strip, ramp| {
                mixer.apply_strips(&[state.word()], ramp).unwrap();
                mixer.enqueue(0, Some(&[0.5, -0.125]), 2, 1).unwrap();
                let mut out = [0.; 2];
                mixer.render(&mut out).unwrap();
                out
            };
            let at = |i: u32| if mask & (1u32 << i) != 0 { 1. } else { 0.5 };
            let expected = [-0.25 * at(0) + 0.125 * at(1), -0.25 * at(2) + 0.125 * at(3)];
            assert_eq!(frame(strip, 1), expected);
            assert_eq!(frame(strip.edit(Mute(true)).unwrap(), 1), [0., 0.]);
            assert_eq!(strip.coefficients(true), [0.; 4]);
            assert_eq!(frame(strip, 2), expected.map(|v| v * 0.5));
            assert_eq!(frame(strip, 2), expected);
        }
        let pre = Strip::new(0).unwrap().edit(PreFader(0, true)).unwrap();
        mixer.apply_strips(&[0], 1).unwrap();
        mixer.enqueue(0, None, 1, 1).unwrap();
        mixer.render(&mut [0.; 2]).unwrap();
        mixer.apply_strips(&[pre.word()], 2).unwrap();
        mixer.enqueue(0, Some(&[0.5; 2]), 1, 2).unwrap();
        let mut out = [0.; 4];
        mixer.render(&mut out).unwrap();
        assert_eq!(out, [0.25, 0., 0.5, 0.]);
    }

    #[test]
    fn asynchronous_lane_follows_fast_and_slow_packets_through_the_live_fifo() {
        use crate::clock_sync::{Point, Servo, State};
        use std::f64::consts::TAU;
        for actual in [47988u64, 48012, 48024] {
            let mut mixer = Mixer::with_clocks(
                &[1024, 1024],
                1,
                &[48000, 48000],
                48000,
                ClockMode::FirstInput,
            )
            .unwrap();
            mixer.apply_strips(&[0, 1000], 1).unwrap();
            assert_eq!(mixer.conversion_delay, 31);
            let mut servo = Servo::start(false);
            let mut input = 0_u64;
            let mut graph = 0_u64;
            let mut tone = [0.; 481];
            let mut worst = 0;
            let mut last = 0.;
            let mut greatest = 0.0f32;
            let mut block = [0.; 2 * 481];
            // 40 s of generated PCM. Independent generator and master packet
            // counts drive the real FIFOs, ASRC, envelope, bus and renderer.
            for i in 0..4000_u64 {
                let tick = 1 + i * 100000;
                let stamp = |position| {
                    Some(Point {
                        position,
                        tick,
                        frequency: 48000,
                        epoch: 0,
                    })
                };
                let count = (actual * (i + 1) / 100 - input) as usize;
                for (j, slot) in tone[..count].iter_mut().enumerate() {
                    *slot = (TAU * 1000. * (input + j as u64) as f64 / actual as f64).sin() as f32
                        * 0.25;
                }
                mixer.enqueue(1, Some(&tone[..count]), 1, count).unwrap();
                mixer.enqueue(0, None, 2, 480).unwrap();
                let frames = mixer.ready_frames();
                let mixed = &mut block[..2 * frames];
                mixer.render(mixed).unwrap();
                for &[l, r] in mixed.as_chunks::<2>().0 {
                    assert_eq!(l, r);
                    if graph > 2048 {
                        assert!((l - last).abs() < 0.034);
                        greatest = greatest.max(l.abs());
                    }
                    last = l;
                    graph += 1;
                }
                let error = mixer.queued(1) as i64 - mixer.queued(0) as i64;
                worst = worst.max(error.abs());
                let trim = servo.update(stamp(input), stamp(i * 480), error, 48000);
                mixer.steer(1, trim);
                input += count as u64;
            }
            println!(
                "synthetic_source={actual} graph_frames={graph} max_queue_delta={worst} trim_ppb={}",
                servo.reading.trim
            );
            assert_eq!(servo.reading.state, State::Tracking);
            assert_eq!(mixer.stats.missed + mixer.stats.discarded, 0);
            assert!(greatest > 0.249 && greatest < 0.251 && worst < 180);
            assert_eq!(graph + mixer.queued(0) as u64, 4000 * 480);
            assert!(mixer.queued(0) + mixer.queued(1) < 40);
        }
    }

    #[test]
    fn mixed_clocks_align_and_cancel_across_unequal_packet_boundaries() {
        use std::f64::consts::TAU;
        let mut mixer = Mixer::with_rates(&[512, 512], 2, &[44100, 48000], 48000).unwrap();
        let polarity = Strip::new(1000)
            .unwrap()
            .edit(crate::strip::Edit::Invert(true))
            .unwrap();
        mixer
            .apply_strips(&[1000, polarity.word(), 0, 1000], 1)
            .unwrap();
        let delay = mixer.conversion_delay;
        assert_eq!(delay, 34);
        let mono = |rate: usize| {
            (0..rate / 20)
                .map(|n| (2000. * TAU * n as f64 / rate as f64).sin() as f32 * 0.5)
                .collect::<Vec<_>>()
        };
        let source = mono(44100);
        let reference = mono(48000);
        for (packet, same) in source
            .as_chunks::<147>()
            .0
            .iter()
            .zip(reference.as_chunks::<160>().0)
        {
            mixer.enqueue(0, Some(&packet[..1]), 1, 1).unwrap();
            mixer.enqueue(0, Some(&packet[1..]), 1, 146).unwrap();
            mixer.enqueue(1, Some(same), 1, 160).unwrap();
            assert_eq!(mixer.ready_frames(), 160);
            let mut dest = [0.; 640];
            mixer.render_all(&mut dest).unwrap();
            for (i, frame) in dest
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .skip(2 * delay + 2)
            {
                assert!(frame[0].abs() < 0.00015);
                assert_eq!(frame[0], frame[1]);
                assert_eq!(frame[2], same[i - delay]);
                assert_eq!(frame[3], same[i - delay]);
            }
        }
        assert_eq!(mixer.stats.missed + mixer.stats.discarded, 0);
        mixer.enqueue(0, Some(&[0.25; 147]), 1, 147).unwrap();
        mixer.discontinuity(0);
        assert_eq!(mixer.queued(0), 0);
        assert_eq!(mixer.stats.discarded, 160);
        mixer.enqueue(0, None, 1, 147).unwrap();
        mixer.enqueue(1, None, 1, 160).unwrap();
        mixer.render(&mut [0.; 320]).unwrap();
        assert_eq!(mixer.input_peak(0), 0.);
        assert!(Mixer::with_rates(&[512], 1, &[44100, 48000], 48000).is_err());
    }

    #[test]
    fn sparse_bus_assignments_cross_the_previous_single_destination_boundary() {
        let mut mixer = Mixer::with_buses(&[1; 128], 129).unwrap();
        let mut sends = vec![0; 128 * 129];
        for bus in 0..129 {
            sends[bus * 128 + bus % 128] = 1000;
        }
        mixer.apply_strips(&sends, 1).unwrap();
        for port in 0..128 {
            mixer
                .enqueue(port, Some(&[port as f32 / 128.]), 1, 1)
                .unwrap();
        }
        let mut all = [0.; 129 * 2];
        mixer.render_all(&mut all).unwrap();
        for (i, &pair) in all.as_chunks::<2>().0.iter().enumerate() {
            assert_eq!(pair, [(i % 128) as f32 / 128.; 2]);
        }
    }

    #[test]
    fn master_ramp_continues_on_silent_rows_and_survives_unrelated_edits() {
        let mut mixer = Mixer::with_buses(&[8], 2).unwrap();
        let mut levels = [0, 0, 1000, 1024 + 500];
        mixer.apply_mix(&levels, 4).unwrap();
        let mut next = |levels: &[u32; 4]| {
            mixer.apply_mix(levels, 4).unwrap();
            mixer.enqueue(0, Some(&[0.5]), 1, 1).unwrap();
            let mut pair = [0.; 2];
            mixer.render_bus(&mut pair, 1).unwrap();
            pair[0]
        };
        assert_eq!(next(&levels), 0.);
        levels[0] = 500;
        assert_eq!(next(&levels), 0.);
        levels[0] = 1000;
        assert_eq!(next(&levels), 0.);
        levels[1] = 1000;
        assert_eq!(next(&levels), 0.);
        levels[3] = 500;
        for n in 1..=4 {
            levels[0] = n;
            // The send started one frame earlier. Its fade overlaps the master fade.
            let send = (n + 1).min(4) as f32 / 4.;
            let master = n as f32 / 8.;
            assert_eq!(next(&levels), 0.5 * send * master);
        }
    }

    #[test]
    fn masters_follow_summation_before_clipping_and_keep_their_own_ramps() {
        let mut m = Mixer::with_buses(&[16, 16], 2).unwrap();
        let mut levels = [1000, 1000, 1000, 1000, 500, 250];
        m.apply_mix(&levels, 1).unwrap();
        let feed = |m: &mut Mixer, n| {
            for port in 0..2 {
                m.enqueue(port, Some(&[0.75; 16][..n]), 1, n).unwrap();
            }
        };
        feed(&mut m, 1);
        let mut frame = [0.; 4];
        m.render_all(&mut frame).unwrap();
        assert_eq!(frame, [0.75, 0.75, 0.375, 0.375]);
        assert_eq!(m.bus_peaks(), [0.75, 0.375]);
        assert_eq!(m.input_peak(1), 0.75);
        assert_eq!(m.stats.clipped, 0);
        // Keep pre-fader sends live. An invalid output must reject the whole edit.
        levels[0] = 1 << 28;
        levels[5] = 2048;
        assert!(m.apply_mix(&levels, 1).is_err());
        feed(&mut m, 1);
        m.render_all(&mut frame).unwrap();
        assert_eq!(frame, [0.75, 0.75, 0.375, 0.375]);
        levels[5] = 1024 + 250;
        m.apply_mix(&levels, 2).unwrap();
        feed(&mut m, 2);
        let mut out = [0.; 4];
        m.render_bus(&mut out, 1).unwrap();
        assert_eq!(out, [0.1875, 0.1875, 0., 0.]);
        assert_eq!(m.stats.peak, 0.75);
        levels[5] = 250;
        m.apply_mix(&levels, 2).unwrap();
        feed(&mut m, 2);
        m.render_bus(&mut out, 1).unwrap();
        assert_eq!(out, [0.1875, 0.1875, 0.375, 0.375]);
    }

    #[test]
    fn buses_share_frames_but_keep_independent_sends_solos_and_meters() {
        use crate::strip::Edit::*;
        assert!(Mixer::with_buses(&[2], 0).is_err());
        assert!(Mixer::with_buses(&[2, 2], usize::MAX).is_err());
        let mut mixer = Mixer::with_buses(&[129, 129], 4).unwrap();
        let solo = Strip::new(500).unwrap().edit(Solo(true)).unwrap().word();
        let flipped = Strip::new(1000).unwrap().edit(Invert(true)).unwrap().word();
        let levels = [solo, 1000, 0, flipped, 0, 0, 500, 1000];
        mixer.apply_strips(&levels, 1).unwrap();
        assert!(mixer.apply_strips(&[0, 0, 0, 0, 0, 0, 0, 1001], 1).is_err());
        assert!(mixer.apply_strips(&[0, 0], 1).is_err());
        for count in [129, 1, 128, 7] {
            mixer
                .enqueue(0, Some(&[0.5; 129][..count]), 1, count)
                .unwrap();
            mixer
                .enqueue(1, Some(&[0.125, -0.25].repeat(count)), 2, count)
                .unwrap();
            assert!(mixer.render_all(&mut [0.; 6]).is_err());
            assert_eq!(mixer.ready_frames(), count);
            let mut out = vec![99.; count * 8];
            mixer.render_all(&mut out).unwrap();
            for &frame in out.as_chunks::<8>().0 {
                assert_eq!(frame, [0.25, 0.25, -0.125, 0.25, 0., 0., 0.375, 0.]);
            }
            assert_eq!(mixer.bus_peaks(), [0.25, 0.25, 0., 0.375]);
            assert_eq!(mixer.stats.peak, 0.25);
            assert_eq!(mixer.ready_frames(), 0);
        }
        mixer.apply_strips(&[0, 0, 1000, 0, 0, 0, 0, 0], 2).unwrap();
        mixer.enqueue(0, Some(&[0.5; 2]), 1, 2).unwrap();
        mixer.enqueue(1, None, 1, 2).unwrap();
        let mut main = [99.; 4];
        mixer.render(&mut main).unwrap();
        assert_eq!(main, [0.125, 0.125, 0., 0.]);
        assert_eq!(mixer.bus_peaks()[1], 0.5);
        mixer.enqueue(0, Some(&[0.75]), 1, 1).unwrap();
        mixer.enqueue(1, None, 1, 1).unwrap();
        assert!(mixer.render_bus(&mut [0.; 2], 4).is_err());
        assert_eq!(mixer.ready_frames(), 1);
        let mut aux = [99.; 2];
        mixer.render_bus(&mut aux, 1).unwrap();
        assert_eq!(aux, [0.75, 0.75]);
        assert_eq!(mixer.bus_peaks(), [0., 0.75, 0., 0.]);
        assert_eq!(mixer.stats.missed, 0);
    }

    #[test]
    fn routing_ramps_cross_block_boundaries_and_invalid_changes_are_atomic() {
        let mut m = Mixer::prepare(&[4, 4]).unwrap();
        m.apply_strips(&[1000, 0], 1).unwrap();
        assert!(m.apply_strips(&[0, 1001], 1).is_err());
        m.enqueue(0, Some(&[1., 1.]), 1, 2).unwrap();
        m.enqueue(1, None, 1, 2).unwrap();
        let mut out = [0.; 2];
        m.render(&mut out).unwrap();
        assert_eq!(out, [1., 1.]);
        let left = Strip::new(1000)
            .unwrap()
            .edit(crate::strip::Edit::Route(3, false))
            .unwrap();
        m.apply_strips(&[left.word(), 0], 2).unwrap();
        m.render(&mut out).unwrap();
        assert_eq!(out, [1., 0.5]);
        m.enqueue(0, Some(&[1.]), 1, 1).unwrap();
        m.enqueue(1, None, 1, 1).unwrap();
        m.render(&mut out).unwrap();
        assert_eq!(out, [1., 0.]);
    }

    #[test]
    fn odd_period_does_not_add_a_padded_tail() {
        let mut m = Mixer::prepare(&[1024]).unwrap();
        let mut block = [0.; 960];
        m.set_gain(0, 1., 1).unwrap();
        for _ in 0..20 {
            m.enqueue(0, Some(&[0.25; 480]), 1, 480).unwrap();
            m.render(&mut block).unwrap();
            assert!(block.iter().all(|&x| x == 0.25));
        }
        assert_eq!(m.stats.missed, 0);
        assert_eq!(m.queued(0), 0);
    }
}
