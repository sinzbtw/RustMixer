//! Shared-mode event streams. Keep COM and its activated services on one thread.
use crate::audio::Endpoint;
use std::ptr::null_mut;
use windows::{
    Win32::{
        Foundation::*,
        Media::Audio::*,
        System::{Com::*, Threading::*},
    },
    core::{Error, GUID, PCWSTR, Result, w},
};

struct OwnedEvent(HANDLE);
impl Drop for OwnedEvent {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub struct Multimedia(HANDLE);
impl Multimedia {
    pub fn audio() -> Result<Self> {
        unsafe { AvSetMmThreadCharacteristicsW(w!("Audio"), &mut 0).map(Self) }
    }
}
impl Drop for Multimedia {
    fn drop(&mut self) {
        unsafe {
            let _ = AvRevertMmThreadCharacteristics(self.0);
        }
    }
}

pub struct Stream<'a> {
    pub client: IAudioClient,
    event: OwnedEvent,
    pub rate: u32,
    pub channels: usize,
    pub frames: u32,
    pub period_100ns: i64,
    pub float_pcm: bool,
    _endpoint: &'a Endpoint,
}

impl<'a> Stream<'a> {
    pub fn shared(endpoint: &'a Endpoint, loopback: bool) -> Result<Self> {
        if endpoint.input && loopback {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        unsafe {
            let event = OwnedEvent(CreateEventW(None, false, false, PCWSTR::null())?);
            let client: IAudioClient = endpoint.device.Activate(CLSCTX_ALL, None)?;
            let mut period = 0;
            client.GetDevicePeriod(Some(&mut period), None)?;
            let format = client.GetMixFormat()?;
            let wave = format
                .as_ref()
                .ok_or_else(|| Error::from_hresult(E_POINTER))?;
            let rate = wave.nSamplesPerSec;
            let channels = usize::from(wave.nChannels);
            let float_pcm = wave.wBitsPerSample == 32
                && usize::from(wave.nBlockAlign) == 4 * channels
                && (wave.wFormatTag == 3
                    || (wave.wFormatTag == 0xfffe
                        && usize::from(wave.cbSize)
                            >= size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()
                        && {
                            let subtype = (*format.cast::<WAVEFORMATEXTENSIBLE>()).SubFormat;
                            subtype == GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71)
                        }));
            let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | if loopback {
                    AUDCLNT_STREAMFLAGS_LOOPBACK
                } else {
                    0
                };
            let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 0, 0, format, None);
            CoTaskMemFree(Some(format.cast()));
            init?;
            client.SetEventHandle(event.0)?;
            let frames = client.GetBufferSize()?;
            if channels == 0 || frames == 0 || rate == 0 || period <= 0 {
                return Err(Error::from_hresult(E_INVALIDARG));
            }
            Ok(Self {
                client,
                event,
                rate,
                channels,
                frames,
                period_100ns: period,
                float_pcm,
                _endpoint: endpoint,
            })
        }
    }

    pub fn event(&self) -> HANDLE {
        self.event.0
    }
    pub fn start(&self) -> Result<()> {
        unsafe { self.client.Start() }
    }
    pub fn stop(&self) -> Result<()> {
        unsafe { self.client.Stop() }
    }
}

pub fn wait(events: &[HANDLE]) -> Result<Option<usize>> {
    let result = unsafe { WaitForMultipleObjects(events, false, 100) };
    if result == WAIT_TIMEOUT {
        return Ok(None);
    }
    if result.0 < events.len() as u32 {
        return Ok(Some(result.0 as usize));
    }
    Err(Error::from_thread())
}

pub struct RenderTime {
    clock: IAudioClock,
    frequency: u64,
}

impl RenderTime {
    pub fn frequency(&self) -> u64 {
        self.frequency
    }

    pub(crate) fn sample(&self) -> Result<Option<crate::clock_sync::Point>> {
        Ok(self
            .read()?
            .map(|(position, tick)| crate::clock_sync::Point {
                position,
                tick,
                frequency: self.frequency,
                epoch: 0,
            }))
    }

    /// Position ticks in device units and QPC in 100 ns, sampled together.
    pub fn read(&self) -> Result<Option<(u64, u64)>> {
        use windows::core::Interface;
        let mut position = 0;
        let mut tick = 0;
        // The generated Result<()> wrapper merges S_FALSE with S_OK. A late
        // reading must be skipped, with no retry loop inside the device event.
        let status = unsafe {
            (self.clock.vtable().GetPosition)(self.clock.as_raw(), &mut position, &mut tick)
        };
        status.ok()?;
        if status != S_OK || tick == 0 {
            return Ok(None);
        }
        Ok(Some((position, tick)))
    }
}

pub struct Output<'a> {
    writer: IAudioRenderClient,
    pub stream: Stream<'a>,
}
impl<'a> Output<'a> {
    pub fn open(endpoint: &'a Endpoint) -> Result<Self> {
        if endpoint.input {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        let stream = Stream::shared(endpoint, false)?;
        let writer = unsafe { stream.client.GetService()? };
        let output = Self { writer, stream };
        output.silence(output.stream.frames)?;
        Ok(output)
    }

    /// Acquire the render master once, before raising worker priority.
    pub fn timebase(&self) -> Result<RenderTime> {
        let clock: IAudioClock = unsafe { self.stream.client.GetService()? };
        let frequency = unsafe { clock.GetFrequency()? };
        if frequency == 0 {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        Ok(RenderTime { clock, frequency })
    }

    pub fn available(&self) -> Result<u32> {
        let used = unsafe { self.stream.client.GetCurrentPadding()? };
        self.stream
            .frames
            .checked_sub(used)
            .ok_or_else(|| Error::from_hresult(E_UNEXPECTED))
    }

    /// Publish only complete interleaved f32 frames to the selected shared stream.
    pub fn write(&self, samples: &[f32]) -> Result<()> {
        let channels = self.stream.channels;
        if !self.stream.float_pcm
            || !samples.len().is_multiple_of(channels)
            || samples.len() / channels > self.stream.frames as usize
        {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        let count = (samples.len() / channels) as u32;
        if count == 0 {
            return Ok(());
        }
        unsafe {
            let dst = self.writer.GetBuffer(count)?;
            if dst.is_null() {
                self.writer
                    .ReleaseBuffer(count, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
                return Err(Error::from_hresult(E_POINTER));
            }
            std::ptr::copy_nonoverlapping(samples.as_ptr().cast::<u8>(), dst, size_of_val(samples));
            self.writer.ReleaseBuffer(count, 0)
        }
    }

    pub fn silence(&self, n: u32) -> Result<()> {
        if n == 0 {
            return Ok(());
        }
        unsafe {
            self.writer.GetBuffer(n)?;
            self.writer
                .ReleaseBuffer(n, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)
        }
    }
}

pub struct Capture<'a> {
    reader: IAudioCaptureClient,
    pub stream: Stream<'a>,
}

pub struct Packet<'a> {
    pub frames: u32,
    pub flags: u32,
    pub position: u64,
    pub timestamp: u64,
    pub data: Option<&'a [f32]>,
}

impl<'a> Capture<'a> {
    pub fn open(endpoint: &'a Endpoint) -> Result<Self> {
        let stream = Stream::shared(endpoint, !endpoint.input)?;
        if !stream.float_pcm {
            return Err(Error::new(E_INVALIDARG, "Shared endpoint requires f32"));
        }
        let reader = unsafe { stream.client.GetService()? };
        Ok(Self { reader, stream })
    }

    /// The slice borrows one WASAPI packet and never outlives ReleaseBuffer.
    pub fn read(&mut self, consume: impl FnOnce(Packet<'_>)) -> Result<bool> {
        unsafe {
            if self.reader.GetNextPacketSize()? == 0 {
                return Ok(false);
            }
            let mut ptr = null_mut();
            let (mut frames, mut flags, mut position, mut timestamp) = (0, 0, 0, 0);
            self.reader.GetBuffer(
                &mut ptr,
                &mut frames,
                &mut flags,
                Some(&mut position),
                Some(&mut timestamp),
            )?;
            if frames == 0 {
                self.reader.ReleaseBuffer(0)?;
                return Ok(false);
            }
            let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
            if frames > self.stream.frames || (!silent && (ptr.is_null() || !ptr.is_aligned())) {
                self.reader.ReleaseBuffer(frames)?;
                return Err(Error::from_hresult(E_UNEXPECTED));
            }
            let data = if silent {
                None
            } else {
                Some(std::slice::from_raw_parts(
                    ptr.cast::<f32>(),
                    frames as usize * self.stream.channels,
                ))
            };
            consume(Packet {
                frames,
                flags,
                position,
                timestamp,
                data,
            });
            self.reader.ReleaseBuffer(frames)?;
            Ok(true)
        }
    }
}
