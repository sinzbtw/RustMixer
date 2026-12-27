//! One shared event worker. The control server and device selection stay outside RT.
use crate::{
    audio::Monitor,
    control::Control,
    mix::Mixer,
    wasapi::{Capture, Multimedia, Output, wait},
};
use std::{
    sync::atomic::Ordering::{Acquire, Relaxed, Release},
    time::{Duration, Instant},
};
use windows::{
    Win32::{Foundation::*, Media::Audio::*},
    core::{Error, Result},
};

#[derive(Debug)]
pub struct Input {
    pub capture: bool,
    pub key: String,
    pub gain: u32,
}

#[derive(Debug)]
pub enum Sink {
    Meter,
    Silent(String),
    Playback(String),
}

pub struct Config {
    pub inputs: Vec<Input>,
    pub sink: Sink,
    pub duration: Duration,
}

fn invalid(reason: &'static str) -> Error {
    Error::new(E_INVALIDARG, reason)
}

impl Config {
    pub fn parse(args: &[String]) -> std::result::Result<Self, &'static str> {
        let mut args = args.iter().map(String::as_str);
        let mut sink = None;
        let mut inputs = Vec::new();
        let mut duration = None;
        while let Some(arg) = args.next() {
            match arg {
                "--capture" | "--loopback" => {
                    let key = args.next().ok_or("Missing endpoint")?.to_owned();
                    let gain = args
                        .next()
                        .and_then(|s| s.parse::<u32>().ok())
                        .filter(|v| *v <= 1000)
                        .ok_or("Gain must be 0..1000 permille")?;
                    inputs.push(Input {
                        capture: arg == "--capture",
                        key,
                        gain,
                    });
                }
                "--analyze" if sink.is_none() => sink = Some(Sink::Meter),
                "--silence-to" | "--monitor-to" if sink.is_none() => {
                    let key = args.next().ok_or("Missing output")?.to_owned();
                    sink = Some(if arg == "--silence-to" {
                        Sink::Silent(key)
                    } else {
                        Sink::Playback(key)
                    });
                }
                "--seconds" if duration.is_none() => {
                    let seconds = args
                        .next()
                        .and_then(|s| s.parse::<u64>().ok())
                        .filter(|v| (1..=86400).contains(v))
                        .ok_or("Duration must be 1..86400 seconds")?;
                    duration = Some(Duration::from_secs(seconds));
                }
                _ => return Err("Unexpected argument or duplicate destination"),
            }
        }
        let sink =
            sink.ok_or("Select one sink: --analyze, --monitor-to NAME or --silence-to NAME")?;
        if matches!(sink, Sink::Silent(_)) != inputs.is_empty() {
            return Err("Silence requires no sources. Analysis and monitoring require sources.");
        }
        if inputs.len() > 64usize - usize::from(!matches!(sink, Sink::Meter)) {
            return Err(
                "This stream group exceeds WaitForMultipleObjects. Partition the hardware clocks.",
            );
        }
        Ok(Self {
            inputs,
            sink,
            duration: duration.ok_or("Supply --seconds N")?,
        })
    }
}

#[derive(Debug, Default)]
pub struct Stats {
    pub capture_packets: u64,
    pub captured_frames: u64,
    pub produced_frames: u64,
    pub gaps: u64,
    pub timeouts: u64,
    pub empty: u64,
    pub missed: u64,
    pub dropped: u64,
    pub non_finite: u64,
    pub clipped: u64,
    pub peak: f32,
    pub cost_max_us: u64,
    pub cost_p99_us: u64,
    pub work_events: u64,
    pub mmcss: bool,
    pub rate: u32,
    pub period_us: i64,
    pub buffer: u32,
    pub service_over_period: u64,
}

struct Inlet<'a> {
    client: Capture<'a>,
    packets: u64,
}

pub fn run(config: &Config, control: &Control) -> Result<Stats> {
    run_instrumented(config, control, || ())
}

/// Thread-local diagnostics for the WASAPI service loop, including event waits.
/// Return a guard dropped on normal exit and on early errors.
pub fn run_instrumented<T>(
    config: &Config,
    control: &Control,
    begin: impl FnOnce() -> T,
) -> Result<Stats> {
    let monitor = Monitor::open()?;
    let mut selected = Vec::new();
    let mut sources = Vec::new();
    let mut capacity = Vec::new();
    let mut events = Vec::new();
    let mut stats = Stats::default();
    let mut largest = 0;
    let output = match &config.sink {
        Sink::Meter => None,
        Sink::Playback(key) | Sink::Silent(key) => {
            let endpoint = monitor.select(false, key)?;
            selected.push(endpoint.id());
            let out = Output::open(endpoint)?;
            if !out.stream.float_pcm || out.stream.channels != 2 {
                return Err(invalid("Stereo f32 output required"));
            }
            largest = out.stream.frames as usize;
            stats.rate = out.stream.rate;
            stats.period_us = out.stream.period_100ns / 10;
            stats.buffer = out.stream.frames;
            events.push(out.stream.event());
            Some(out)
        }
    };
    for source in &config.inputs {
        let endpoint = monitor.select(source.capture, &source.key)?;
        let id = endpoint.id();
        if selected.contains(&id) {
            return Err(invalid("Duplicate device or feedback from output to input"));
        }
        selected.push(id);
        let client = Capture::open(endpoint)?;
        if !matches!(client.stream.channels, 1 | 2) {
            return Err(invalid("This path supports mono and stereo"));
        }
        if stats.rate == 0 {
            stats.rate = client.stream.rate;
            stats.period_us = client.stream.period_100ns / 10;
            stats.buffer = client.stream.frames;
        }
        if client.stream.rate != stats.rate {
            return Err(invalid("Different clock rates require ASRC"));
        }
        largest = largest.max(client.stream.frames as usize);
        capacity.push((client.stream.frames as usize + stats.buffer as usize) * 2);
        events.push(client.stream.event());
        sources.push(Inlet { client, packets: 0 });
    }
    let mut mix = if sources.is_empty() {
        None
    } else {
        Some(Mixer::prepare(&capacity).map_err(|_| invalid("Invalid stereo plan"))?)
    };
    let mut scratch = vec![0.; 2 * largest];
    let mut hist = [0u64; 4097];
    let mut applied = None;
    let ramp = (stats.rate as usize / 200).max(1);
    for source in sources.iter().rev() {
        source.client.stream.start()?;
    }
    if let Some(out) = &output {
        out.stream.start()?;
    }
    let start = Instant::now();
    let priority = Multimedia::audio().ok();
    stats.mmcss = priority.is_some();
    let observation = begin();
    while !control.stop.load(Acquire) && start.elapsed() < config.duration {
        let Some(_) = wait(&events)? else {
            stats.timeouts += 1;
            continue;
        };
        let stamp = Instant::now();
        let mut frames = 0;
        if let Some(mixer) = &mut mix {
            let version = control.revision.load(Acquire);
            if applied != Some(version) {
                for (i, value) in control.levels.iter().enumerate() {
                    if mixer
                        .set_gain(i, value.load(Acquire) as f32 / 1000., ramp)
                        .is_err()
                    {
                        return Err(Error::from_hresult(E_UNEXPECTED));
                    }
                }
                applied = Some(version);
                control.applied.store(version, Release);
            }
            for (i, source) in sources.iter_mut().enumerate() {
                let channels = source.client.stream.channels;
                // Bound the drain even if a malfunctioning producer never becomes empty.
                let mut drained = 0usize;
                let mut failed = false;
                while drained < source.client.stream.frames as usize
                    && source.client.read(|packet| {
                        if source.packets > 0
                            && packet.flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0
                        {
                            stats.gaps += 1;
                        }
                        source.packets += 1;
                        stats.capture_packets += 1;
                        stats.captured_frames += u64::from(packet.frames);
                        drained += packet.frames as usize;
                        failed |= mixer
                            .enqueue(i, packet.data, channels, packet.frames as usize)
                            .is_err();
                    })?
                {}
                if failed {
                    return Err(Error::from_hresult(E_UNEXPECTED));
                }
            }
            // An analysis bus has no render deadline. Never consume a lane just
            // because the other endpoint delivered its corresponding packet first.
            if output.is_none() {
                frames = mixer.ready_frames();
            }
        }
        if let Some(out) = &output {
            let vacant = out.available()?;
            if vacant == out.stream.frames {
                stats.empty += 1;
            }
            frames = vacant as usize;
            if mix.is_none() {
                out.silence(vacant)?;
            }
        }
        if let Some(mixer) = &mut mix {
            while frames > 0 {
                let n = frames.min(largest);
                let dst = &mut scratch[..2 * n];
                if mixer.render(dst).is_err() {
                    return Err(Error::from_hresult(E_UNEXPECTED));
                }
                if let Some(out) = &output {
                    out.write(dst)?;
                }
                stats.peak = stats.peak.max(mixer.stats.peak);
                control.peak.store(mixer.stats.peak.to_bits(), Relaxed);
                stats.produced_frames += n as u64;
                frames -= n;
            }
            stats.missed = mixer.stats.missed;
            stats.dropped = mixer.stats.discarded;
            stats.clipped = mixer.stats.clipped;
            stats.non_finite = mixer.stats.invalid;
        } else {
            stats.produced_frames += frames as u64;
        }
        control.gaps.store(stats.gaps, Relaxed);
        control
            .xruns
            .store(stats.missed + stats.dropped + stats.empty, Relaxed);
        control.frames.store(stats.produced_frames, Release);
        let us = stamp.elapsed().as_micros() as u64;
        stats.work_events += 1;
        stats.cost_max_us = stats.cost_max_us.max(us);
        if us >= stats.period_us as u64 {
            stats.service_over_period += 1;
        }
        hist[us.min(4096) as usize] += 1;
    }
    drop(observation);
    drop(priority);
    if let Some(out) = &output {
        out.stream.stop()?;
    }
    for source in &sources {
        source.client.stream.stop()?;
    }
    if stats.work_events == 0
        || stats.produced_frames == 0
        || sources.iter().any(|s| s.packets == 0)
    {
        return Err(Error::new(
            E_FAIL,
            "No data delivered on at least one selected endpoint",
        ));
    }
    let rank = (stats.work_events * 99).div_ceil(100);
    let mut total = 0;
    for (us, count) in hist.into_iter().enumerate() {
        total += count;
        if total >= rank {
            stats.cost_p99_us = us as u64;
            break;
        }
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(args: &str) -> std::result::Result<Config, &'static str> {
        Config::parse(
            &args
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>(),
        )
    }
    #[test]
    fn destination_and_scope_must_be_explicit() {
        for args in [
            "--capture a 10 --seconds 4",
            "--capture a 1001 --analyze --seconds 4",
            "--capture a 100 --silence-to b --seconds 60",
            "--monitor-to b --seconds 3",
            "--analyze --seconds 0",
            "--capture a 0 --analyze --monitor-to b --seconds 60",
        ] {
            assert!(parse(args).is_err());
        }
        assert!(parse("--capture a 500 --capture b 500 --analyze --seconds 30").is_ok());
        assert!(parse("--silence-to card --seconds 3").is_ok());
    }
}
