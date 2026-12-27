//! Measure two render clocks without playing PCM. Nothing is recorded.
use rustmixer_lab::{
    audio::Monitor,
    wasapi::{Multimedia, Output, wait},
};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::IAudioClock;

#[derive(Clone, Copy)]
struct Reading {
    position: u64,
    qpc: u64,
}

fn read(clock: &IAudioClock) -> windows::core::Result<Reading> {
    let mut sample = Reading {
        position: 0,
        qpc: 0,
    };
    unsafe {
        clock.GetPosition(&mut sample.position, Some(&mut sample.qpc))?;
    }
    Ok(sample)
}

fn elapsed(first: Reading, last: Reading, hz: u64) -> Option<f64> {
    let frames = last.position.checked_sub(first.position)?;
    let qpc = last.qpc.checked_sub(first.qpc)?;
    if frames == 0 || qpc == 0 || hz == 0 {
        return None;
    }
    Some(frames as f64 / hz as f64 - qpc as f64 / 1e7)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 3 {
        return Err("Use clocks SECONDS OUTPUT_1 OUTPUT_2 (exact name or ID)".into());
    }
    let seconds = args[0].parse::<u32>()?;
    if !(2..=7200).contains(&seconds) {
        return Err("seconds must be 2..7200".into());
    }
    let monitor = Monitor::routes()?;
    let a = monitor.select(false, &args[1])?;
    let b = monitor.select(false, &args[2])?;
    if a.id() == b.id() {
        return Err("Select two distinct outputs".into());
    }
    let left = Output::open(a);
    let right = Output::open(b);
    if let Err(err) = &left {
        eprintln!("output 1: {err}");
    }
    if let Err(err) = &right {
        eprintln!("output 2: {err}");
    }
    let outputs = [left?, right?];
    let events = outputs.each_ref().map(|o| o.stream.event());
    let clocks: [IAudioClock; 2] = unsafe {
        [
            outputs[0].stream.client.GetService()?,
            outputs[1].stream.client.GetService()?,
        ]
    };
    let freq = unsafe { [clocks[0].GetFrequency()?, clocks[1].GetFrequency()?] };
    let mut observations = Vec::with_capacity(seconds as usize + 1);
    let mut frames = [0u64; 2];
    let mut empty = [0u32; 2];
    let mut timeouts = 0;
    let priority = Multimedia::audio()?;
    outputs[0].stream.start()?;
    outputs[1].stream.start()?;
    let start = Instant::now();
    let mut next = Duration::from_millis(200);
    let end = Duration::from_secs(u64::from(seconds));
    while start.elapsed() < end {
        if let Some(i) = wait(&events)? {
            let vacant = outputs[i].available()?;
            if vacant == outputs[i].stream.frames {
                empty[i] += 1;
            }
            outputs[i].silence(vacant)?;
            frames[i] += u64::from(vacant);
        } else {
            timeouts += 1;
        }
        if start.elapsed() >= next {
            observations.push((
                start.elapsed().as_secs_f64(),
                read(&clocks[0])?,
                read(&clocks[1])?,
            ));
            next += Duration::from_secs(1);
        }
    }
    for out in &outputs {
        out.stream.stop()?;
    }
    drop(priority);
    eprintln!(
        "sample_rate={:?} period_100ns={:?} capacity={:?} frames={frames:?} empty_after_start={empty:?} timeouts={timeouts}",
        outputs.each_ref().map(|x| x.stream.rate),
        outputs.each_ref().map(|x| x.stream.period_100ns),
        outputs.each_ref().map(|x| x.stream.frames)
    );
    let &(zero, a0, b0) = observations.first().ok_or("No clock samples")?;
    println!("elapsed_s,a_us,b_us,delta_us,ppm");
    let mut invalid = 0;
    for (t, x, y) in observations.into_iter().skip(1) {
        if let (Some(s), Some(r)) = (elapsed(a0, x, freq[0]), elapsed(b0, y, freq[1])) {
            let d = (s - r) * 1e6;
            println!(
                "{:.6},{:.3},{:.3},{d:.3},{:.4}",
                t - zero,
                s * 1e6,
                r * 1e6,
                d / (t - zero)
            );
        } else {
            invalid += 1;
        }
    }
    eprintln!("invalid_samples={invalid}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalizes_different_clock_units_and_rejects_reset() {
        let x = Reading {
            position: 25,
            qpc: 100,
        };
        let y = Reading {
            position: 48025,
            qpc: 10_000_100,
        };
        assert_eq!(elapsed(x, y, 48000), Some(0.));
        assert_eq!(elapsed(y, x, 48000), None);
    }
}
