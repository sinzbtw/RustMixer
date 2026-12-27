//! Single-direction probe. Captured PCM is reduced to a peak and never sent to an output.
use rustmixer_lab::{
    audio::Monitor,
    wasapi::{Capture, Multimedia, Output, wait},
};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR,
};

#[derive(Default)]
struct Counters {
    frames: u64,
    packets: u64,
    empty: u64,
    timeouts: u64,
    bad_clock: u64,
    peak: f32,
    gaps: u64,
    lost: u64,
    expected: Option<u64>,
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 3 || !matches!(args[0].as_str(), "capture" | "silence" | "loopback") {
        return Err("io-probe capture|silence|loopback SECONDS EXACT_NAME_OR_ID".into());
    }
    let seconds = args[1].parse::<u32>()?;
    if !(1..=3600).contains(&seconds) {
        return Err("Seconds must be 1..3600".into());
    }
    let duration = Duration::from_secs(seconds.into());
    let monitor = Monitor::routes()?;
    let endpoint = monitor.select(args[0] == "capture", &args[2])?;
    let mut stats = Counters::default();
    let mut cost = Vec::with_capacity(1_000 * seconds as usize);
    let mut gaps = Vec::with_capacity(cost.capacity());
    let mut input = None;
    let mut output = None;
    if args[0] == "silence" {
        output = Some(Output::open(endpoint)?);
    } else {
        input = Some(Capture::open(endpoint)?);
    }
    let stream = output.as_ref().map(|o| &o.stream);
    let (event, buffer, hz, period, channels) = {
        let client = stream
            .or_else(|| input.as_ref().map(|c| &c.stream))
            .unwrap();
        (
            client.event(),
            client.frames,
            client.rate,
            client.period_100ns,
            client.channels,
        )
    };
    let mut prev = None;
    let priority = Multimedia::audio()?;
    if let Some(c) = &input {
        c.stream.start()?;
    }
    if let Some(r) = &output {
        r.stream.start()?;
    }
    let start = Instant::now();
    while start.elapsed() < duration {
        if wait(&[event])?.is_none() {
            stats.timeouts += 1;
            continue;
        }
        let now = Instant::now();
        let count = stats.packets;
        if let Some(c) = &mut input {
            while c.read(|packet| {
                if stats.packets > 0
                    && packet.flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0
                {
                    stats.gaps += 1;
                }
                if packet.flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0 {
                    stats.bad_clock += 1;
                    stats.expected = None;
                } else {
                    if let Some(n) = stats.expected {
                        stats.lost += packet.position.saturating_sub(n);
                    }
                    stats.expected = packet.position.checked_add(u64::from(packet.frames));
                }
                if let Some(block) = packet.data {
                    for s in block {
                        stats.peak = stats.peak.max(s.abs());
                    }
                }
                stats.packets += 1;
                stats.frames += u64::from(packet.frames);
            })? && start.elapsed() < duration
            {}
        }
        if let Some(o) = &output {
            let n = o.available()?;
            if n == o.stream.frames {
                stats.empty += 1;
            }
            o.silence(n)?;
            if n > 0 {
                stats.frames += u64::from(n);
                stats.packets += 1;
            }
        }
        if stats.packets > count && cost.len() < cost.capacity() {
            cost.push(now.elapsed().as_micros() as u64);
            if let Some(t) = prev.replace(now) {
                gaps.push(now.duration_since(t).as_micros() as u64);
            }
        }
    }
    if let Some(c) = &input {
        c.stream.stop()?;
    }
    if let Some(r) = &output {
        r.stream.stop()?;
    }
    drop(priority);
    println!(
        "mode={} hz={hz} channels={channels} period_us={} capacity_frames={buffer} packets={} frames={} discontinuities={} missing_frames={} clock_errors={} empty_after_start={} timeouts={} peak={:.5}",
        args[0],
        period / 10,
        stats.packets,
        stats.frames,
        stats.gaps,
        stats.lost,
        stats.bad_clock,
        stats.empty,
        stats.timeouts,
        stats.peak
    );
    for (metric, mut values) in [("wake_us", gaps), ("service_us", cost)] {
        values.sort_unstable();
        let n = values.len();
        if n > 0 {
            println!(
                "{metric} count={n} p50={} p95={} p99={} max={}",
                values[(n - 1) / 2],
                values[(n * 95).div_ceil(100) - 1],
                values[(n * 99).div_ceil(100) - 1],
                values[n - 1]
            );
        }
    }
    if stats.frames == 0 {
        return Err("No frames delivered".into());
    }
    Ok(())
}
