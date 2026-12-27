//! Offline numerical workload. No audio endpoint is opened.
use rustmixer_lab::graph::{Plan, SendLevel};
use std::{hint::black_box, time::Instant};

const FRAMES: usize = 128;
const RATE: u128 = 48_000;

#[derive(Clone, Copy)]
struct Timing {
    p99_ns: u128,
    max_ns: u128,
    late: usize,
}

impl Timing {
    fn from_sorted(values: &[u128]) -> Self {
        let period_numerator = FRAMES as u128 * 1_000_000_000;
        Self {
            p99_ns: values[(values.len() * 99).div_ceil(100) - 1],
            max_ns: values[values.len() - 1],
            late: values
                .iter()
                .filter(|&&ns| ns * RATE >= period_numerator)
                .count(),
        }
    }
    fn within_budget(&self) -> bool {
        self.p99_ns * 2 * RATE <= FRAMES as u128 * 1_000_000_000 && self.late == 0
    }
}

fn main() {
    let mut check = false;
    for arg in std::env::args().skip(1) {
        if arg != "--check" || check {
            eprintln!("Usage: graph-cost [--check]");
            std::process::exit(2);
        }
        check = true;
    }
    let mut passed = true;
    for inputs in [2, 8, 32, 128] {
        passed &= sample(inputs, 2, true);
        if inputs >= 8 {
            passed &= sample(inputs, 8, false);
            passed &= sample(inputs, 8, true);
        }
    }
    if check && !passed {
        std::process::exit(1);
    }
}

fn sample(inputs: usize, buses: usize, dense: bool) -> bool {
    let frames = FRAMES;
    let destinations = if dense { buses } else { 2 };
    let edges: Vec<_> = (0..inputs)
        .flat_map(|from| {
            let first = if dense { 0 } else { from };
            (0..destinations).map(move |offset| SendLevel {
                from,
                to: inputs + (first + offset) % buses,
                gain: if offset % 2 == 0 { 1. } else { -0.5 } / inputs as f32,
            })
        })
        .collect();
    let mut plan = Plan::compile(inputs, buses, frames, &edges).unwrap();
    let block = vec![0.25; inputs * frames];
    let mut costs = Vec::with_capacity(10000);
    for i in 0..10500 {
        let start = Instant::now();
        black_box(plan.process(black_box(&block)).unwrap());
        if i >= 500 {
            costs.push(start.elapsed().as_nanos());
        }
    }
    costs.sort_unstable();
    let mean = costs.iter().sum::<u128>() / costs.len() as u128;
    let timing = Timing::from_sorted(&costs);
    // An even sparse fan-in receives half positive sends and half negative.
    let expected = (0.25 - 0.125) / buses as f32;
    let output = plan.process(&block).unwrap();
    for (bus, group) in output.chunks_exact(frames).enumerate() {
        let value = match (dense, bus % 2) {
            (true, 0) => 0.25,
            (true, _) => -0.125,
            (false, _) => expected,
        };
        assert!(group.iter().all(|x| (*x - value).abs() < 1e-6));
    }
    println!(
        "inputs={inputs} buses={buses} dense={dense} routes={} mean_ns={mean} p50_ns={} p95_ns={} p99_ns={} max_ns={} late={} within_budget={}",
        edges.len(),
        costs[4999],
        costs[9499],
        timing.p99_ns,
        timing.max_ns,
        timing.late,
        timing.within_budget()
    );
    timing.within_budget()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_rounding_at_half_or_full_period() {
        let mut cases = [1_333_333u128; 100];
        cases[99] = 2_666_666;
        assert!(Timing::from_sorted(&cases).within_budget());
        cases[98] += 1;
        assert!(!Timing::from_sorted(&cases).within_budget());
        cases[98] -= 1;
        cases[99] += 1;
        assert_eq!(Timing::from_sorted(&cases).late, 1);
        assert!(!Timing::from_sorted(&cases).within_budget());
    }
}
