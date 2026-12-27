//! Event-driven WASAPI probe. Discard each packet without dereferencing PCM.
use std::{
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Media::Audio::*,
        System::{Com::*, Threading::*},
    },
    core::{Error, PCWSTR, Result},
};

struct Session;
impl Drop for Session {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
struct Event(HANDLE);
impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[derive(Default)]
struct Stats {
    packets: u64,
    frames: u64,
    silent: u64,
    breaks: u64,
    bad_clock: u64,
    timeouts: u64,
    gaps: Vec<u64>,
    previous: Option<Instant>,
}

impl Stats {
    fn observe(&mut self, frames: u32, flags: u32) {
        self.frames += u64::from(frames);
        self.silent += u64::from(flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0);
        self.bad_clock += u64::from(flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0);
        // The first packet may report a discontinuity on stream startup.
        if self.packets > 0 && flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0 {
            self.breaks += 1;
        }
        self.packets += 1;
    }

    fn event(&mut self, now: Instant) {
        if let Some(last) = self.previous.replace(now) {
            self.gaps.push((now - last).as_micros() as u64);
        }
    }
}

fn main() -> Result<()> {
    let seconds = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "10".to_owned())
        .parse::<u64>()
        .ok()
        .filter(|v| (1..=300).contains(v))
        .ok_or_else(|| {
            Error::new(
                windows::Win32::Foundation::E_INVALIDARG,
                "Use periods [1..300]",
            )
        })?;
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _session = Session;
        // Declared before client, so Windows can no longer signal the event when it closes.
        let event = Event(CreateEventW(None, false, false, PCWSTR::null())?);
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let output = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = output.Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        let Some(wave) = format.as_ref() else {
            return Err(Error::from_hresult(windows::Win32::Foundation::E_POINTER));
        };
        let hz = wave.nSamplesPerSec;
        let init = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            0,
            0,
            format,
            None,
        );
        CoTaskMemFree(Some(format.cast()));
        init?;
        client.SetEventHandle(event.0)?;
        let capture: IAudioCaptureClient = client.GetService()?;
        let buffer = client.GetBufferSize()?;
        let mut stats = Stats {
            gaps: Vec::with_capacity(seconds as usize * 1000),
            ..Stats::default()
        };
        client.Start()?;
        let start = Instant::now();
        let end = start + Duration::from_secs(seconds);
        while Instant::now() < end {
            let wait = WaitForSingleObject(event.0, 100);
            if wait == WAIT_TIMEOUT {
                stats.timeouts += 1;
                continue;
            }
            if wait != WAIT_OBJECT_0 {
                return Err(Error::from_thread());
            }
            let before = stats.packets;
            let timestamp = Instant::now();
            while capture.GetNextPacketSize()? > 0 && Instant::now() < end {
                let mut ptr = null_mut();
                let mut frames = 0;
                let mut flags = 0;
                capture.GetBuffer(&mut ptr, &mut frames, &mut flags, None, None)?;
                capture.ReleaseBuffer(frames)?;
                if frames == 0 {
                    break;
                }
                stats.observe(frames, flags);
            }
            if before != stats.packets {
                stats.event(timestamp);
            }
        }
        client.Stop()?;
        stats.gaps.sort_unstable();
        let n = stats.gaps.len();
        println!(
            "hz={hz} buffer_frames={buffer} packets={} frames={} silent_packets={} discontinuities={} clock_errors={} waits_100ms={}",
            stats.packets,
            stats.frames,
            stats.silent,
            stats.breaks,
            stats.bad_clock,
            stats.timeouts
        );
        if n > 0 {
            println!(
                "wake_intervals={n} p50_us={} p95_us={} p99_us={} max_us={}",
                stats.gaps[(n - 1) / 2],
                stats.gaps[(n * 95).div_ceil(100) - 1],
                stats.gaps[(n * 99).div_ceil(100) - 1],
                stats.gaps[n - 1]
            );
        } else {
            println!("Insufficient packets to estimate wake intervals.");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn initial_flag_is_not_a_dropout() {
        let mut stats = Stats::default();
        let flag = AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32;
        stats.observe(480, flag);
        assert_eq!(stats.breaks, 0);
        stats.observe(240, flag | AUDCLNT_BUFFERFLAGS_SILENT.0 as u32);
        assert_eq!(
            (stats.frames, stats.packets, stats.silent, stats.breaks),
            (720, 2, 1, 1)
        );
    }
}
