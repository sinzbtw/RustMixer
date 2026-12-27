//! Stage 1 bounded, single-thread FIFOs for the shared WASAPI event loop.
use crate::graph::{Invalid, Plan, SendLevel};
use std::collections::VecDeque;

pub const BLOCK: usize = 128;
pub const STEREO: usize = 2;

struct Port {
    fifo: VecDeque<[f32; 2]>,
    capacity: usize,
    current: f32,
    target: f32,
    ramp: usize,
    step: f32,
    running: bool,
}

#[derive(Default, Debug, PartialEq, Clone, Copy)]
pub struct Metrics {
    pub missed: u64,
    pub discarded: u64,
    pub clipped: u64,
    pub invalid: u64,
    pub peak: f32,
}

pub struct Mixer {
    ports: Vec<Port>,
    plan: Plan,
    block: Vec<f32>,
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
        if capacities.is_empty() || capacities.contains(&0) {
            return Err(Invalid::InvalidPort);
        }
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
                current: 0.,
                target: 0.,
                ramp: 0,
                step: 0.,
                running: false,
            });
        }
        Ok(Self {
            ports,
            plan,
            block: vec![0.; inputs * BLOCK],
            stats: Metrics::default(),
        })
    }
    pub fn queued(&self, index: usize) -> usize {
        self.ports[index].fifo.len()
    }

    pub fn set_gain(&mut self, index: usize, gain: f32, transition: usize) -> Result<(), Invalid> {
        if !gain.is_finite() || !(0.0..=1.).contains(&gain) || transition == 0 {
            return Err(Invalid::InvalidGain);
        }
        let p = self.ports.get_mut(index).ok_or(Invalid::InvalidPort)?;
        if gain != p.target {
            p.target = gain;
            p.ramp = transition;
            p.step = (gain - p.current) / transition as f32;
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
            if port.fifo.len() == port.capacity {
                port.fifo.pop_front();
                self.stats.discarded += 1;
            }
            port.fifo.push_back(frame);
        }
        Ok(())
    }

    /// Render complete frames. Partial quanta are mixed without rounding the stream up.
    pub fn render(&mut self, destination: &mut [f32]) -> Result<(), Invalid> {
        if !destination.len().is_multiple_of(STEREO) {
            return Err(Invalid::Size);
        }
        self.stats.peak = 0.;
        for chunk in destination.chunks_mut(BLOCK * STEREO) {
            let frames = chunk.len() / STEREO;
            for (index, p) in self.ports.iter_mut().enumerate() {
                let start = index * STEREO * BLOCK;
                let lanes = &mut self.block[start..start + STEREO * BLOCK];
                if frames != BLOCK {
                    lanes.fill(0.);
                }
                for i in 0..frames {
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
                    if p.ramp != 0 {
                        p.ramp -= 1;
                        p.current = if p.ramp == 0 {
                            p.target
                        } else {
                            p.current + p.step
                        };
                    }
                    lanes[i] = l * p.current;
                    lanes[BLOCK + i] = r * p.current;
                }
            }
            let mixed = self.plan.process(&self.block)?;
            for (i, pair) in chunk.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                for ch in 0..2 {
                    let sample = clean(mixed[ch * BLOCK + i], &mut self.stats.invalid);
                    self.stats.peak = self.stats.peak.max(sample.abs());
                    self.stats.clipped += u64::from(sample.abs() > 1.);
                    pair[ch] = sample.clamp(-1., 1.);
                }
            }
        }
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
