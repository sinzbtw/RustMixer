//! Compile a feed-forward routing plan away from the audio thread.
use std::collections::{HashSet, VecDeque};

#[derive(Clone, Copy, Debug)]
pub struct SendLevel {
    pub from: usize,
    pub to: usize,
    pub gain: f32,
}

#[derive(Debug, PartialEq)]
pub enum Invalid {
    NoBlock,
    InvalidPort,
    InvalidGain,
    Duplicate,
    Feedback,
    Size,
}

pub struct Plan {
    frames: usize,
    inputs: usize,
    samples: Vec<f32>,
    sends: Vec<SendLevel>,
}

/// Resolve dependencies before activation, including zero-gain and reverse-index edges.
pub(crate) fn schedule(
    inputs: usize,
    nodes: usize,
    edges: &[SendLevel],
) -> Result<(Vec<usize>, Vec<SendLevel>), Invalid> {
    let mut outgoing = vec![Vec::new(); nodes];
    let mut indegree = vec![0; nodes];
    let mut seen = HashSet::new();
    for &edge in edges {
        if edge.to < inputs || edge.to >= nodes || edge.from >= nodes {
            return Err(Invalid::InvalidPort);
        }
        if !edge.gain.is_finite() {
            return Err(Invalid::InvalidGain);
        }
        if !seen.insert((edge.from, edge.to)) {
            return Err(Invalid::Duplicate);
        }
        outgoing[edge.from].push(edge);
        indegree[edge.to] += 1;
    }
    let mut ready: VecDeque<_> = (0..nodes).filter(|&n| indegree[n] == 0).collect();
    let mut order = Vec::with_capacity(nodes);
    let mut sends = Vec::with_capacity(edges.len());
    while let Some(n) = ready.pop_front() {
        order.push(n);
        for &edge in &outgoing[n] {
            if edge.gain != 0. {
                sends.push(edge);
            }
            indegree[edge.to] -= 1;
            if indegree[edge.to] == 0 {
                ready.push_back(edge.to);
            }
        }
    }
    if order.len() != nodes {
        return Err(Invalid::Feedback);
    }
    Ok((order, sends))
}

impl Plan {
    /// Each node is one mono lane. The first 'inputs' lanes are sources.
    pub fn compile(
        inputs: usize,
        buses: usize,
        frames: usize,
        edges: &[SendLevel],
    ) -> Result<Self, Invalid> {
        if frames == 0 {
            return Err(Invalid::NoBlock);
        }
        let nodes = inputs.checked_add(buses).ok_or(Invalid::Size)?;
        let len = nodes.checked_mul(frames).ok_or(Invalid::Size)?;
        let mut samples = Vec::new();
        samples.try_reserve_exact(len).map_err(|_| Invalid::Size)?;
        samples.resize(len, 0.);
        let (_, sends) = schedule(inputs, nodes, edges)?;
        Ok(Self {
            frames,
            inputs,
            samples,
            sends,
        })
    }

    /// Inputs and returned buses use contiguous planar f32 buffers.
    pub fn process(&mut self, source: &[f32]) -> Result<&[f32], Invalid> {
        let split = self.frames * self.inputs;
        if source.len() != split {
            return Err(Invalid::Size);
        }
        self.samples[..split].copy_from_slice(source);
        self.samples[split..].fill(0.);
        for edge in &self.sends {
            let read = edge.from * self.frames;
            let write = edge.to * self.frames;
            // Self edges were rejected during cycle detection.
            let (src, dst) = if read < write {
                let (left, right) = self.samples.split_at_mut(write);
                (&left[read..read + self.frames], &mut right[..self.frames])
            } else {
                let (left, right) = self.samples.split_at_mut(read);
                (&right[..self.frames], &mut left[write..write + self.frames])
            };
            for (x, y) in src.iter().zip(dst) {
                *y += *x * edge.gain;
            }
        }
        Ok(&self.samples[split..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn send(from: usize, to: usize, gain: f32) -> SendLevel {
        SendLevel { from, to, gain }
    }
    #[test]
    fn fan_out_and_reverse_order_bus_sum() {
        let mut plan = Plan::compile(
            2,
            2,
            2,
            &[
                send(3, 2, 0.5),
                send(0, 3, 1.),
                send(1, 2, -1.),
                send(0, 2, 0.25),
            ],
        )
        .unwrap();
        assert_eq!(
            plan.process(&[1., 0., 0.5, 1.]).unwrap(),
            &[0.25, -1., 1., 0.]
        );
        assert_eq!(plan.process(&[0.; 4]).unwrap(), &[0.; 4]);
        assert_eq!(plan.process(&[0.; 3]), Err(Invalid::Size));
    }
    #[test]
    fn rejects_disconnected_cycles_even_when_muted() {
        for edges in [vec![send(1, 1, 1.)], vec![send(1, 2, 1.), send(2, 1, 0.)]] {
            assert!(matches!(
                Plan::compile(1, 2, 16, &edges),
                Err(Invalid::Feedback)
            ));
        }
    }
    #[test]
    fn validates_before_processing() {
        let edge = send(0, 1, 1.);
        for (routes, error) in [
            (vec![edge, edge], Invalid::Duplicate),
            (vec![send(0, 0, 1.)], Invalid::InvalidPort),
            (vec![send(0, 3, 1.)], Invalid::InvalidPort),
            (vec![send(0, 1, f32::NAN)], Invalid::InvalidGain),
        ] {
            assert_eq!(Plan::compile(1, 1, 16, &routes).err(), Some(error));
        }
        assert_eq!(Plan::compile(1, 1, 0, &[]).err(), Some(Invalid::NoBlock));
        assert_eq!(
            Plan::compile(1, usize::MAX, 1, &[]).err(),
            Some(Invalid::Size)
        );
    }
    #[test]
    fn every_permutation_of_three_buses_keeps_the_result() {
        for order in [
            [1, 2, 3],
            [1, 3, 2],
            [2, 3, 1],
            [2, 1, 3],
            [3, 1, 2],
            [3, 2, 1],
        ] {
            let [a, b, c] = order;
            let mut plan =
                Plan::compile(1, 3, 1, &[send(b, c, 0.5), send(a, b, 0.5), send(0, a, 1.)])
                    .unwrap();
            assert_eq!(plan.process(&[1.]).unwrap()[c - 1], 0.25);
        }
    }
}
