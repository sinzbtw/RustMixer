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
    pub recover: bool,
    pub buses: usize,
    pub monitor_bus: usize,
    pub analysis_rate: Option<u32>,
    pub sync_clocks: bool,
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
        let mut recover = false;
        let mut buses = 1;
        let mut analysis_rate = None;
        let mut sync_clocks = false;
        let mut monitor_bus = None;
        while let Some(arg) = args.next() {
            match arg {
                "--analysis-rate" if analysis_rate.is_none() => {
                    analysis_rate = Some(
                        args.next()
                            .and_then(|n| n.parse::<u32>().ok())
                            .filter(|&hz| crate::resample::supported(hz))
                            .ok_or("Analysis rate must be 8000..192000 Hz")?,
                    );
                }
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
                "--sync-clocks" if !sync_clocks => sync_clocks = true,
                "--silence-to" | "--monitor-to" if sink.is_none() => {
                    let key = args.next().ok_or("Missing output")?.to_owned();
                    sink = Some(if arg == "--silence-to" {
                        Sink::Silent(key)
                    } else {
                        Sink::Playback(key)
                    });
                }
                "--recover" if !recover => recover = true,
                "--aux" => buses += 1,
                "--monitor-bus" if monitor_bus.is_none() => {
                    monitor_bus = Some(
                        args.next()
                            .and_then(|n| n.parse::<usize>().ok())
                            .ok_or("Expected a bus index")?,
                    );
                }
                "--seconds" if duration.is_none() => {
                    let seconds = args
                        .next()
                        .and_then(|s| s.parse::<u64>().ok())
                        .filter(|v| (1..=259200).contains(v))
                        .ok_or("Duration must be 1..259200 seconds")?;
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
        if analysis_rate.is_some() && !matches!(sink, Sink::Meter) {
            return Err("Use --analysis-rate only with --analyze");
        }
        if let Some(index) = monitor_bus
            && (!matches!(sink, Sink::Playback(_)) || index >= buses)
        {
            return Err("Select an existing monitor bus with --monitor-to");
        }
        if buses > 1 && inputs.is_empty() {
            return Err("Auxiliary sends require capture or loopback inputs.");
        }
        if sync_clocks && (inputs.is_empty() || (matches!(sink, Sink::Meter) && inputs.len() < 2)) {
            return Err(
                "Clock sync requires two analysis inputs or an explicit monitor destination",
            );
        }
        if inputs.len() > 64usize - usize::from(!matches!(sink, Sink::Meter)) {
            return Err(
                "This stream group exceeds WaitForMultipleObjects. Partition the hardware clocks.",
            );
        }
        Ok(Self {
            inputs,
            sink,
            recover,
            buses,
            analysis_rate,
            sync_clocks,
            monitor_bus: monitor_bus.unwrap_or(0),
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
    pub converter_delay_frames: usize,
    pub period_us: i64,
    pub buffer: u32,
    pub reopen_attempts: u64,
    pub service_over_period: u64,
}

struct Inlet<'a> {
    client: Capture<'a>,
    packets: u64,
    clock: crate::clock::Tracker,
}

/// Resolve unique friendly names once. During recovery a name resembling an
/// old device ID must never acquire an existing route.
struct Binding {
    capture: bool,
    id: String,
}

impl Binding {
    fn pin(monitor: &Monitor, capture: bool, selector: &str) -> Result<Self> {
        Ok(Self {
            capture,
            id: monitor.select(capture, selector)?.id().to_owned(),
        })
    }
    fn find<'a>(&self, monitor: &'a Monitor) -> Result<&'a crate::audio::Endpoint> {
        monitor
            .rows
            .iter()
            .find(|row| self.matches(row.input, row.id()))
            .ok_or_else(|| Error::from_hresult(AUDCLNT_E_DEVICE_INVALIDATED))
    }
    fn matches(&self, capture: bool, id: &str) -> bool {
        self.capture == capture && self.id == id
    }
}

struct Group {
    sources: Vec<Binding>,
    output: Option<Binding>,
    monitor_bus: usize,
    analysis_rate: Option<u32>,
    sync_clocks: bool,
    deadline: Instant,
}

impl Group {
    fn bind(config: &Config, monitor: &Monitor) -> Result<Self> {
        let output = match &config.sink {
            Sink::Meter => None,
            Sink::Playback(key) | Sink::Silent(key) => Some(Binding::pin(monitor, false, key)?),
        };
        let mut sources: Vec<Binding> = Vec::new();
        for port in &config.inputs {
            let item = Binding::pin(monitor, port.capture, &port.key)?;
            if output
                .iter()
                .chain(&sources)
                .any(|other| other.id == item.id)
            {
                return Err(invalid("Duplicate device or feedback from output to input"));
            }
            sources.push(item);
        }
        Ok(Self {
            sources,
            output,
            monitor_bus: config.monitor_bus,
            analysis_rate: config.analysis_rate,
            sync_clocks: config.sync_clocks,
            deadline: Instant::now() + config.duration,
        })
    }
}

fn transient(error: &Error) -> bool {
    matches!(
        error.code(),
        AUDCLNT_E_DEVICE_INVALIDATED
            | AUDCLNT_E_RESOURCES_INVALIDATED
            | AUDCLNT_E_ENDPOINT_CREATE_FAILED
            | AUDCLNT_E_SERVICE_NOT_RUNNING
    )
}

/// All waits, COM enumeration and graph reconstruction occur after the audio
/// guard and stream handles of the previous group have been released.
fn backoff(tries: u32, until: Instant, control: &Control) -> Result<()> {
    let delay = Duration::from_millis(100 << tries.min(3));
    let wake = (Instant::now() + delay).min(until);
    while !control.stop.load(Acquire) {
        let now = Instant::now();
        if now >= until {
            return Err(Error::from_hresult(AUDCLNT_E_DEVICE_INVALIDATED));
        }
        if now >= wake {
            break;
        }
        std::thread::sleep((wake - now).min(Duration::from_millis(20)));
    }
    Ok(())
}

struct Session {
    stats: Stats,
    hist: [u64; 4097],
}

pub fn run(config: &Config, control: &Control) -> Result<Stats> {
    run_instrumented(config, control, || Ok(()))
}

/// Thread-local diagnostics for the WASAPI service loop, including event waits.
/// Return a guard dropped on normal exit and on early errors.
pub fn run_instrumented<T>(
    config: &Config,
    control: &Control,
    begin: impl Fn() -> Result<T>,
) -> Result<Stats> {
    if config.inputs.len() != control.input_peaks.len() || config.buses != control.bus_peaks.len() {
        return Err(invalid("Control port count must match the stream group"));
    }
    let first = Monitor::routes()?;
    let group = Group::bind(config, &first)?;
    let mut monitor = Some(first);
    let mut session = Session {
        stats: Stats::default(),
        hist: [0; 4097],
    };
    let mut offline = None;
    let mut attempt = 0;
    loop {
        if control.stop.load(Acquire) {
            break;
        }
        let before = session.stats.produced_frames;
        let result = monitor
            .take()
            .map_or_else(Monitor::routes, Ok)
            .and_then(|devices| session.process_group(&group, &devices, control, &begin));
        match result {
            Ok(()) => break,
            Err(e) if config.recover && transient(&e) => {
                let stats = &mut session.stats;
                let now = Instant::now();
                if offline.is_none() || stats.produced_frames > before {
                    offline = Some(now);
                    attempt = 0;
                    stats.gaps += 1;
                    control.gaps.store(stats.gaps, Release);
                    control.peak.store(0, Relaxed);
                    for clock in &control.clocks {
                        clock.clear();
                    }
                    for meter in control.input_peaks.iter().chain(control.bus_peaks.iter()) {
                        meter.store(0, Relaxed);
                    }
                }
                let expires = group
                    .deadline
                    .min(offline.unwrap() + Duration::from_secs(10));
                if now >= expires {
                    return Err(e);
                }
                backoff(attempt, expires, control)?;
                attempt += 1;
                stats.reopen_attempts += 1;
            }
            Err(e) => return Err(e),
        }
    }
    let Session { mut stats, hist } = session;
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

impl Session {
    fn process_group<T>(
        &mut self,
        group: &Group,
        monitor: &Monitor,
        control: &Control,
        begin: &impl Fn() -> Result<T>,
    ) -> Result<()> {
        let Self { stats, hist } = self;
        let missed_before = stats.missed;
        let dropped_before = stats.dropped;
        let clipped_before = stats.clipped;
        let invalid_before = stats.non_finite;
        let produced_before = stats.produced_frames;
        stats.buffer = 0;
        stats.rate = 0;
        stats.converter_delay_frames = 0;
        let mut rates = Vec::new();
        let mut sources = Vec::new();
        let mut capacity = Vec::new();
        let mut events = Vec::new();
        let mut largest = 0;
        let output = match &group.output {
            None => None,
            Some(binding) => {
                let endpoint = binding.find(monitor)?;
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
        for source in &group.sources {
            let endpoint = source.find(monitor)?;
            let client = Capture::open(endpoint)?;
            if !matches!(client.stream.channels, 1 | 2) {
                return Err(invalid("This path supports mono and stereo"));
            }
            if stats.rate == 0 {
                stats.rate = group.analysis_rate.unwrap_or(client.stream.rate);
                stats.period_us = client.stream.period_100ns / 10;
                stats.buffer = client.stream.frames;
            }
            let rate = client.stream.rate;
            if rate == 0 || stats.rate == 0 {
                return Err(invalid("Invalid source clock"));
            }
            let converted =
                (u64::from(client.stream.frames) * u64::from(stats.rate)).div_ceil(u64::from(rate));
            let frames =
                usize::try_from(converted).map_err(|_| invalid("Source block too large"))?;
            let size = frames
                .checked_add(stats.buffer as usize)
                .and_then(|n| n.checked_mul(2))
                .ok_or_else(|| invalid("Input queue too large"))?;
            largest = largest.max(frames);
            rates.push(rate);
            capacity.push(size);
            events.push(client.stream.event());
            sources.push(Inlet {
                client,
                packets: 0,
                clock: crate::clock::Tracker::default(),
            });
        }
        use crate::mix::ClockMode;
        let mode = if !group.sync_clocks {
            ClockMode::Fixed
        } else if output.is_some() {
            ClockMode::Playback
        } else {
            ClockMode::FirstInput
        };
        let playback_clock = if mode == ClockMode::Playback {
            Some(
                output
                    .as_ref()
                    .ok_or_else(|| invalid("Missing render clock"))?
                    .timebase()?,
            )
        } else {
            None
        };
        if group.sync_clocks {
            for (i, source) in sources.iter_mut().enumerate() {
                source.clock.servo =
                    crate::clock_sync::Servo::start(mode == ClockMode::FirstInput && i == 0);
            }
        }
        let mut mix = if sources.is_empty() {
            None
        } else {
            Some(
                Mixer::with_clocks(&capacity, control.bus_peaks.len(), &rates, stats.rate, mode)
                    .map_err(|_| invalid("Invalid stereo plan"))?,
            )
        };
        let mut scratch = vec![0.; 2 * largest];
        stats.converter_delay_frames = mix.as_ref().map_or(0, |m| m.conversion_delay);
        let mut levels = vec![0; control.level_count()];
        if let Some(mixer) = &mut mix {
            control
                .patch
                .restore(control.bus_peaks.len(), &mut mixer.routing)
                .map_err(|_| invalid("Invalid saved bus graph"))?;
        }
        for ((meter, &hz), &size) in control.clocks.iter().zip(&rates).zip(&capacity) {
            meter.prepare(hz, stats.rate, size);
        }
        let mut applied = None;
        let ramp = (stats.rate as usize / 200).max(1);
        for source in sources.iter().rev() {
            source.client.stream.start()?;
        }
        if let Some(out) = &output {
            out.stream.start()?;
        }
        let priority = Multimedia::audio().ok();
        stats.mmcss = priority.is_some();
        let observation = begin()?;
        while !control.stop.load(Acquire) && Instant::now() < group.deadline {
            let Some(_) = wait(&events)? else {
                stats.timeouts += 1;
                // An invalidated stream may stop signalling its handle.
                for source in &sources {
                    unsafe {
                        source.client.stream.client.GetCurrentPadding()?;
                    }
                }
                if let Some(out) = &output {
                    out.available()?;
                }
                continue;
            };
            let stamp = Instant::now();
            let mut frames = 0;
            if let Some(mixer) = &mut mix {
                if let Some(version) = control.pending_levels(applied, &mut levels) {
                    if mixer.apply_mix(&levels, ramp).is_err() {
                        return Err(Error::from_hresult(E_UNEXPECTED));
                    }
                    applied = Some(version);
                    control.patch.apply(&mut mixer.routing, version, ramp);
                    control.applied.store(version as u32, Release);
                } else if let Some(current) = applied {
                    control.patch.apply(&mut mixer.routing, current, ramp);
                }
                for (i, source) in sources.iter_mut().enumerate() {
                    let channels = source.client.stream.channels;
                    // Bound the drain even if a malfunctioning producer never becomes empty.
                    let mut drained = 0usize;
                    let mut failed = false;
                    while drained < source.client.stream.frames as usize
                        && source.client.read(|packet| {
                            let gap = source.packets > 0
                                && packet.flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32
                                    != 0;
                            if gap {
                                stats.gaps += 1;
                                mixer.discontinuity(i);
                                source.clock.servo.reset();
                            }
                            let bad_time =
                                packet.flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0;
                            source.clock.observe(
                                packet.position,
                                packet.timestamp,
                                packet.frames,
                                bad_time,
                                gap,
                            );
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
                    source.clock.before_render(mixer.queued(i));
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
                let update_clocks = group.sync_clocks && frames != 0;
                let master = if !update_clocks {
                    None
                } else if let Some(timer) = &playback_clock {
                    timer.sample()?
                } else {
                    sources[0].clock.point(rates[0])
                };
                while frames > 0 {
                    let n = frames.min(largest);
                    let dst = &mut scratch[..2 * n];
                    if mixer.render_bus(dst, group.monitor_bus).is_err() {
                        return Err(Error::from_hresult(E_UNEXPECTED));
                    }
                    if let Some(out) = &output {
                        out.write(dst)?;
                    }
                    stats.peak = stats.peak.max(mixer.stats.peak);
                    control.peak.store(mixer.stats.peak.to_bits(), Relaxed);
                    for (meter, &peak) in control.bus_peaks.iter().zip(mixer.bus_peaks()) {
                        meter.store(peak.to_bits(), Relaxed);
                    }
                    for (i, meter) in control.input_peaks.iter().enumerate() {
                        meter.store(mixer.input_peak(i).to_bits(), Relaxed);
                    }
                    stats.produced_frames += n as u64;
                    frames -= n;
                }
                if update_clocks {
                    let remaining = if mode == ClockMode::FirstInput {
                        mixer.queued(0)
                    } else {
                        0
                    };
                    for (i, source) in sources.iter_mut().enumerate() {
                        let point = source.clock.point(rates[i]);
                        let error = mixer.queued(i) as i64 - remaining as i64;
                        let correction =
                            source.clock.servo.update(point, master, error, stats.rate);
                        mixer.steer(i, correction);
                    }
                }
                for (i, (source, meter)) in sources.iter().zip(&control.clocks).enumerate() {
                    meter.publish(&source.clock, mixer.queued(i));
                }
                stats.missed = missed_before + mixer.stats.missed;
                stats.dropped = dropped_before + mixer.stats.discarded;
                stats.clipped = clipped_before + mixer.stats.clipped;
                stats.non_finite = invalid_before + mixer.stats.invalid;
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
        if !control.stop.load(Acquire)
            && (stats.produced_frames == produced_before || sources.iter().any(|s| s.packets == 0))
        {
            return Err(Error::new(
                E_FAIL,
                "No data delivered on at least one selected endpoint",
            ));
        }
        Ok(())
    }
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
    fn recovery_pins_direction_and_identity_and_requires_consent() {
        let saved = Binding {
            capture: true,
            id: "explicit-id".to_owned(),
        };
        assert!(saved.matches(true, "explicit-id"));
        assert!(!saved.matches(false, "explicit-id"));
        assert!(!saved.matches(true, "OTHER-id"));
        let args = "--loopback left 600 --analyze --seconds 5";
        for seconds in [3600, 86400, 259200] {
            assert_eq!(
                parse(&format!(
                    "--loopback left 500 --analyze --seconds {seconds}"
                ))
                .unwrap()
                .duration
                .as_secs(),
                seconds
            );
        }
        assert!(parse("--loopback left 500 --analyze --seconds 259201").is_err());
        assert!(!parse(args).unwrap().sync_clocks);
        assert!(parse(&format!("{args} --sync-clocks")).is_err());
        assert!(
            parse(&format!("{args} --sync-clocks --loopback right 200"))
                .unwrap()
                .sync_clocks
        );
        assert!(
            parse(&format!(
                "{args} --loopback right 200 --sync-clocks --sync-clocks"
            ))
            .is_err()
        );
        assert!(parse("--seconds 5 --silence-to nowhere --sync-clocks").is_err());
        assert!(
            parse("--seconds 5 --capture source 500 --monitor-to output --sync-clocks")
                .unwrap()
                .sync_clocks
        );
        assert_eq!(parse(args).unwrap().analysis_rate, None);
        assert_eq!(
            parse(&format!("{args} --analysis-rate 44100"))
                .unwrap()
                .analysis_rate,
            Some(44100)
        );
        for extra in ["0", "7999", "192001", "44100 --analysis-rate 96000"] {
            assert!(parse(&format!("{args} --analysis-rate {extra}")).is_err());
        }
        assert!(parse("--capture A 500 --monitor-to B --seconds 2 --analysis-rate 44100").is_err());
        assert!(!parse(args).unwrap().recover);
        assert!(parse(&format!("{args} --recover")).unwrap().recover);
        assert_eq!(
            parse("--capture A 900 --seconds 2 --analyze --aux --aux")
                .unwrap()
                .buses,
            3
        );
        assert!(parse("--silence-to B --seconds 2 --aux").is_err());
        let route = "--capture A 500 --monitor-to B --seconds 8 --aux";
        assert_eq!(parse(route).unwrap().monitor_bus, 0);
        assert_eq!(
            parse(&format!("{route} --monitor-bus 1"))
                .unwrap()
                .monitor_bus,
            1
        );
        for bad in [
            "--monitor-bus 2",
            "--monitor-bus -1",
            "--monitor-bus 0 --monitor-bus 1",
        ] {
            assert!(parse(&format!("{route} {bad}")).is_err());
        }
        assert!(parse(&format!("{args} --monitor-bus 0")).is_err());
        assert!(parse(&format!("{args} --recover --recover")).is_err());
        assert!(!transient(&Error::from_hresult(E_ACCESSDENIED)));
        assert!(!transient(&Error::from_hresult(E_INVALIDARG)));
        assert!(transient(&Error::from_hresult(
            AUDCLNT_E_DEVICE_INVALIDATED
        )));
    }

    #[test]
    fn a_cancelled_or_expired_retry_cannot_reopen_a_stream() {
        let control = Control::new(&[]);
        assert!(backoff(0, Instant::now(), &control).is_err());
        control.stop.store(true, Release);
        backoff(3, Instant::now(), &control).unwrap();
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
