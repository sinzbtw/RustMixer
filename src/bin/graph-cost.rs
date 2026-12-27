//! Offline numerical workload. No audio endpoint is opened.
use rustmixer_lab::graph::{Plan, SendLevel};
use std::{hint::black_box, time::Instant};

fn main() {
    for inputs in [2, 8, 32, 128] {
        let frames = 128;
        let edges: Vec<_> = (0..inputs)
            .flat_map(|from| {
                [
                    SendLevel {
                        from,
                        to: inputs,
                        gain: 1. / inputs as f32,
                    },
                    SendLevel {
                        from,
                        to: inputs + 1,
                        gain: -0.5 / inputs as f32,
                    },
                ]
            })
            .collect();
        let mut plan = Plan::compile(inputs, 2, frames, &edges).unwrap();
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
        println!(
            "inputs={inputs} routes={} mean_ns={mean} p95_ns={} p99_ns={} max_ns={} past_48k_deadline={}",
            edges.len(),
            costs[9499],
            costs[9899],
            costs[9999],
            costs.iter().filter(|&&ns| ns > 2_666_666).count()
        );
    }
}
