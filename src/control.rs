//! Local stage-1 IPC. No paths, PCM, device activation or network operations on this channel.
use std::{
    io::{Error, ErrorKind, Result},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::atomic::{
        AtomicBool, AtomicU32, AtomicU64,
        Ordering::{Acquire, Relaxed, Release, SeqCst},
    },
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
    System::{Pipes::*, Threading::*},
};

use crate::strip::{Edit, Strip};

pub struct Control {
    pub stop: AtomicBool,
    pub frames: AtomicU64,
    pub peak: AtomicU32,
    pub xruns: AtomicU64,
    pub gaps: AtomicU64,
    pub applied: AtomicU32,
    // Even generations identify complete updates. Only the IPC server writes.
    sequence: AtomicU64,
    levels: Box<[AtomicU32]>,
    pub(crate) input_peaks: Box<[AtomicU32]>,
}

impl Control {
    pub fn new(gains: &[u32]) -> Self {
        Self {
            stop: false.into(),
            frames: 0.into(),
            peak: 0.into(),
            xruns: 0.into(),
            gaps: 0.into(),
            applied: 0.into(),
            sequence: 0.into(),
            levels: gains.iter().map(|&gain| AtomicU32::new(gain)).collect(),
            input_peaks: gains.iter().map(|_| AtomicU32::new(0)).collect(),
        }
    }

    /// One bounded pass on the audio thread. Ignore scratch on None.
    /// All sequence and level operations use the same total order. A write
    /// overlapping the copy leaves an odd or changed sequence at validation.
    pub(crate) fn pending_levels(&self, applied: Option<u64>, scratch: &mut [u32]) -> Option<u64> {
        let start = self.sequence.load(SeqCst);
        let revision = start / 2;
        if start & 1 != 0 || applied == Some(revision) || scratch.len() != self.levels.len() {
            return None;
        }
        for (gain, value) in scratch.iter_mut().zip(&self.levels) {
            *gain = value.load(SeqCst);
        }
        (self.sequence.load(SeqCst) == start).then_some(revision)
    }

    fn apply(&self, port: u32, gain: u32) -> bool {
        self.edit(port, Edit::Fader(gain))
    }

    fn edit(&self, port: u32, command: Edit) -> bool {
        let Some(value) = self.levels.get(port as usize) else {
            return false;
        };
        let Some(next) = Strip::from_word(value.load(SeqCst)).and_then(|s| s.edit(command)) else {
            return false;
        };
        self.sequence.fetch_add(1, SeqCst);
        value.store(next.word(), SeqCst);
        self.sequence.fetch_add(1, SeqCst);
        true
    }

    pub fn report(&self) -> String {
        self.snapshot(false)
    }

    fn snapshot(&self, extended: bool) -> String {
        // Only the IPC writer or the controller after worker shutdown formats replies.
        let strips: Vec<_> = self.levels.iter().map(|l| l.load(SeqCst)).collect();
        let states = strips
            .iter()
            .copied()
            .map(|v| Strip::from_word(v).expect("validated strip"));
        let any_solo = states.clone().any(Strip::solo);
        let gains = states
            .map(|s| {
                if extended || (!s.muted() && (!any_solo || s.solo())) {
                    s.gain()
                } else {
                    0
                }
            })
            .collect::<Vec<_>>();
        let mut reply = format!(
            "frames={} peak={:.5} xruns={} discontinuities={} revision={} applied={} gains_permille={:?}",
            self.frames.load(Acquire),
            f32::from_bits(self.peak.load(Relaxed)),
            self.xruns.load(Relaxed),
            self.gaps.load(Relaxed),
            (self.sequence.load(SeqCst) / 2) as u32,
            self.applied.load(Acquire),
            gains
        );
        if extended {
            use std::fmt::Write;
            reply.push_str(" strips=[");
            for (i, (&word, peak)) in strips.iter().zip(&self.input_peaks).enumerate() {
                if i > 0 {
                    reply.push_str(", ");
                }
                write!(reply, "{word:x}:{:x}", peak.load(Relaxed)).unwrap();
            }
            reply.push(']');
        }
        reply
    }
}

const MAGIC: [u8; 4] = *b"RM01";
const REQUEST: usize = 16;
const LIMIT: usize = 4096;

#[derive(Debug, PartialEq)]
pub struct Snapshot {
    pub frames: u64,
    pub peak: f32,
    pub xruns: u64,
    pub gaps: u64,
    pub revision: u32,
    pub applied: u32,
    pub gains: Vec<u32>,
    pub strips: Vec<Strip>,
    pub inputs: Vec<f32>,
}

impl Snapshot {
    pub fn parse(wire: &str) -> Result<Self> {
        let fail = || Error::from(ErrorKind::InvalidData);
        if wire.len() > LIMIT {
            return Err(fail());
        }
        let (wire, details) = match wire.split_once(" strips=[") {
            Some((base, tail)) => (base, Some(tail.strip_suffix(']').ok_or_else(fail)?)),
            None => (wire, None),
        };
        let (fields, levels) = wire.split_once(" gains_permille=[").ok_or_else(fail)?;
        let fields: Vec<_> = fields.split_ascii_whitespace().collect();
        if fields.len() != 6 {
            return Err(fail());
        }
        let value = |n: usize, prefix: &str| fields[n].strip_prefix(prefix).ok_or_else(fail);
        let peak = value(1, "peak=")?.parse::<f32>().map_err(|_| fail())?;
        if !peak.is_finite() || peak < 0. {
            return Err(fail());
        }
        let levels = levels.strip_suffix(']').ok_or_else(fail)?;
        let mut gains = Vec::new();
        if !levels.is_empty() {
            for item in levels.split(", ") {
                let gain = item.parse::<u32>().map_err(|_| fail())?;
                if gain > 1000 || gains.len() >= 64 {
                    return Err(fail());
                }
                gains.push(gain);
            }
        }
        let mut strips = Vec::new();
        let mut inputs = Vec::new();
        if let Some(list) = details {
            for part in list.split(", ").filter(|_| !list.is_empty()) {
                let (word, bits) = part.split_once(':').ok_or_else(fail)?;
                let raw = |s: &str| u32::from_str_radix(s, 16).map_err(|_| fail());
                let strip = Strip::from_word(raw(word)?).ok_or_else(fail)?;
                let peak = f32::from_bits(raw(bits)?);
                if gains.get(strips.len()) != Some(&strip.gain()) || !peak.is_finite() || peak < 0.
                {
                    return Err(fail());
                }
                strips.push(strip);
                inputs.push(peak);
            }
            if strips.len() != gains.len() {
                return Err(fail());
            }
        }
        Ok(Self {
            frames: value(0, "frames=")?.parse().map_err(|_| fail())?,
            peak,
            xruns: value(2, "xruns=")?.parse().map_err(|_| fail())?,
            gaps: value(3, "discontinuities=")?.parse().map_err(|_| fail())?,
            revision: value(4, "revision=")?.parse().map_err(|_| fail())?,
            applied: value(5, "applied=")?.parse().map_err(|_| fail())?,
            gains,
            strips,
            inputs,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    Status,
    Level(u32, u32),
    Mixer,
    Edit(u32, Edit),
    Stop,
}

impl Request {
    pub fn encode(self) -> [u8; REQUEST] {
        let (kind, port, value) = match self {
            Self::Status => (0u32, 0u32, 0u32),
            Self::Level(i, g) => (1, i, g),
            Self::Stop => (2, 0, 0),
            Self::Mixer => (3, 0, 0),
            Self::Edit(port, edit) => {
                let (op, n) = edit.words();
                (op, port, n)
            }
        };
        let mut data = [0; REQUEST];
        data[..4].copy_from_slice(&MAGIC);
        for (word, n) in data[4..]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip([kind, port, value])
        {
            word.copy_from_slice(&n.to_le_bytes());
        }
        data
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != REQUEST || bytes[..4] != MAGIC {
            return None;
        }
        let mut words = bytes[4..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|w| u32::from_le_bytes(*w));
        match (words.next()?, words.next()?, words.next()?) {
            (0, 0, 0) => Some(Self::Status),
            (1, i, v @ 0..=1000) => Some(Self::Level(i, v)),
            (2, 0, 0) => Some(Self::Stop),
            (3, 0, 0) => Some(Self::Mixer),
            (kind, i, n) => Edit::decode(kind, n).map(|edit| Self::Edit(i, edit)),
        }
    }
}

fn address(pid: u32) -> Vec<u16> {
    format!(r"\\.\pipe\RustMixer.v1.{pid}")
        .encode_utf16()
        .chain([0])
        .collect()
}

fn check(ok: i32) -> Result<()> {
    if ok == 0 {
        Err(Error::last_os_error())
    } else {
        Ok(())
    }
}

struct Local(*mut std::ffi::c_void);
impl Drop for Local {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}

fn security() -> Result<Local> {
    // A logon SID, unlike the account SID, is unique to this interactive logon.
    unsafe {
        let mut handle = null_mut();
        check(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut handle,
        ))?;
        let token = OwnedHandle::from_raw_handle(handle);
        let mut size = 0;
        GetTokenInformation(
            token.as_raw_handle(),
            TokenLogonSid,
            null_mut(),
            0,
            &mut size,
        );
        if (size as usize) < size_of::<TOKEN_GROUPS>() || size > 65536 {
            return Err(Error::last_os_error());
        }
        let mut words = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenLogonSid,
            words.as_mut_ptr().cast(),
            size,
            &mut size,
        ))?;
        let info = &*words.as_ptr().cast::<TOKEN_GROUPS>();
        if info.GroupCount != 1 {
            return Err(ErrorKind::PermissionDenied.into());
        }
        let mut sid = null_mut();
        check(ConvertSidToStringSidW(info.Groups[0].Sid, &mut sid))?;
        let _release = Local(sid.cast());
        let mut len = 0;
        while *sid.add(len) != 0 {
            len += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(sid, len));
        let sddl: Vec<_> = format!("D:P(A;;GA;;;{text})")
            .encode_utf16()
            .chain([0])
            .collect();
        let mut descriptor = null_mut();
        check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ))?;
        Ok(Local(descriptor))
    }
}

pub struct Server(OwnedHandle);

impl Server {
    pub fn bind() -> Result<Self> {
        let descriptor = security()?;
        let acl = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        unsafe {
            let h = CreateNamedPipeW(
                address(std::process::id()).as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_MESSAGE
                    | PIPE_READMODE_MESSAGE
                    | PIPE_REJECT_REMOTE_CLIENTS
                    | PIPE_NOWAIT,
                1,
                LIMIT as u32,
                REQUEST as u32,
                0,
                &acl,
            );
            if h == INVALID_HANDLE_VALUE {
                return Err(Error::last_os_error());
            }
            Ok(Self(OwnedHandle::from_raw_handle(h)))
        }
    }

    /// Called on the control thread only. One request per connection.
    pub fn serve(&self, control: &Control) -> Result<()> {
        let handle = self.0.as_raw_handle();
        while !control.stop.load(Acquire) {
            let ok = unsafe { ConnectNamedPipe(handle, null_mut()) };
            if ok == 0 {
                match unsafe { GetLastError() } {
                    ERROR_PIPE_CONNECTED => {}
                    ERROR_PIPE_LISTENING => {
                        sleep(Duration::from_millis(25));
                        continue;
                    }
                    ERROR_NO_DATA => {
                        unsafe {
                            DisconnectNamedPipe(handle);
                        }
                        continue;
                    }
                    _ => return Err(Error::last_os_error()),
                }
            }
            let result = self.exchange(control);
            unsafe {
                DisconnectNamedPipe(handle);
            }
            // A broken client never terminates the engine.
            if let Ok(true) = result {
                control.stop.store(true, Release);
            }
        }
        Ok(())
    }

    fn exchange(&self, control: &Control) -> Result<bool> {
        let pipe = self.0.as_raw_handle();
        let limit = Instant::now() + Duration::from_millis(350);
        let mut data = [0u8; REQUEST];
        let mut size = 0;
        while unsafe {
            ReadFile(
                pipe,
                data.as_mut_ptr(),
                REQUEST as u32,
                &mut size,
                null_mut(),
            )
        } == 0
        {
            if unsafe { GetLastError() } != ERROR_NO_DATA || Instant::now() >= limit {
                return Err(Error::last_os_error());
            }
            sleep(Duration::from_millis(2));
        }
        let request = Request::decode(&data[..size as usize]);
        let answer = match request {
            Some(Request::Status) => control.report(),
            Some(Request::Mixer) => control.snapshot(true),
            Some(Request::Edit(i, edit)) if control.edit(i, edit) => control.snapshot(true),
            Some(Request::Stop) => "stopping".to_owned(),
            Some(Request::Level(i, level)) if control.apply(i, level) => control.report(),
            _ => "invalid request".to_owned(),
        };
        let mut sent = 0;
        let n = answer.len().min(LIMIT);
        unsafe {
            check(WriteFile(
                pipe,
                answer.as_ptr(),
                n as u32,
                &mut sent,
                null_mut(),
            ))?;
        }
        // Give the client a bounded window to read before DisconnectNamedPipe drops output.
        while Instant::now() < limit {
            let mut unread = 0;
            if unsafe { PeekNamedPipe(pipe, null_mut(), 0, null_mut(), &mut unread, null_mut()) }
                == 0
                || unread != 0
            {
                break;
            }
            sleep(Duration::from_millis(2));
        }
        Ok(request == Some(Request::Stop))
    }
}

pub fn send(pid: u32, request: Request) -> Result<String> {
    unsafe {
        let name = address(pid);
        let end = Instant::now() + Duration::from_millis(500);
        let client = loop {
            let h = CreateFileW(
                name.as_ptr(),
                GENERIC_READ | FILE_WRITE_DATA | FILE_WRITE_ATTRIBUTES,
                0,
                null(),
                OPEN_EXISTING,
                SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
                null_mut(),
            );
            if h != INVALID_HANDLE_VALUE {
                break OwnedHandle::from_raw_handle(h);
            }
            if GetLastError() != ERROR_PIPE_BUSY || Instant::now() >= end {
                return Err(std::io::Error::other(format!(
                    "Open pipe: {}",
                    Error::last_os_error()
                )));
            }
            sleep(Duration::from_millis(5));
        };
        let mut actual = 0;
        let h = client.as_raw_handle();
        check(GetNamedPipeServerProcessId(h, &mut actual))?;
        if actual != pid {
            return Err(ErrorKind::PermissionDenied.into());
        }
        let mut size = 0;
        check(WriteFile(
            h,
            request.encode().as_ptr(),
            REQUEST as u32,
            &mut size,
            null_mut(),
        ))?;
        if size as usize != REQUEST {
            return Err(ErrorKind::WriteZero.into());
        }
        let mut reply = [0u8; LIMIT];
        loop {
            let mut bytes = 0;
            check(PeekNamedPipe(
                h,
                null_mut(),
                0,
                null_mut(),
                &mut bytes,
                null_mut(),
            ))?;
            if bytes > 0 {
                break;
            }
            if Instant::now() >= end {
                return Err(ErrorKind::TimedOut.into());
            }
            sleep(Duration::from_millis(2));
        }
        check(ReadFile(
            h,
            reply.as_mut_ptr(),
            LIMIT as u32,
            &mut size,
            null_mut(),
        ))?;
        let answer =
            std::str::from_utf8(&reply[..size as usize]).map_err(|_| ErrorKind::InvalidData)?;
        if answer == "invalid request" {
            return Err(ErrorKind::InvalidInput.into());
        }
        Ok(answer.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_reads_only_valid_bounded_snapshots() {
        let engine = Control::new(&[0, 1000, 998]);
        let wire = engine.report();
        let state = Snapshot::parse(&wire).unwrap();
        assert_eq!(state.gains, [0, 1000, 998]);
        assert_eq!(
            Snapshot::parse(&Control::new(&[]).report())
                .unwrap()
                .gains
                .len(),
            0
        );
        for invalid in [
            wire.replace("0.00000", "NaN"),
            wire.replace("998", "1001"),
            wire.replace("frames", "bytes"),
            wire[..wire.len() - 1].to_string(),
            "x".repeat(LIMIT + 1),
        ] {
            assert!(Snapshot::parse(&invalid).is_err());
        }
    }
    #[test]
    fn audio_skips_incomplete_gains_and_coalesces_completed_commands() {
        let control = Control::new(&[200, 400]);
        let mut gains = [0, 0];
        assert_eq!(control.pending_levels(None, &mut gains), Some(0));
        assert_eq!(gains, [200, 400]);
        assert_eq!(control.pending_levels(Some(0), &mut gains), None);

        // Pause the writer between storing the first gain and committing it.
        control.sequence.store(1, SeqCst);
        control.levels[0].store(800, SeqCst);
        assert_eq!(control.pending_levels(Some(0), &mut gains), None);
        assert_eq!(gains, [200, 400]);
        control.sequence.store(2, SeqCst);
        assert!(control.apply(1, 0));
        assert_eq!(control.pending_levels(Some(0), &mut gains), Some(2));
        assert_eq!(gains, [800, 0]);
        assert_eq!(Snapshot::parse(&control.report()).unwrap().revision, 2);

        // Reopening a stream needs the last complete set even if no command changed.
        gains.fill(0);
        assert_eq!(control.pending_levels(None, &mut gains), Some(2));
        assert_eq!(gains, [800, 0]);
    }

    #[test]
    fn a_published_revision_identifies_the_entire_gain_vector() {
        let control = Control::new(&[0, 0]);
        std::thread::scope(|scope| {
            let writer = scope.spawn(|| {
                for n in 1..=50_000 {
                    assert!(control.apply(0, n % 1001));
                    assert!(control.apply(1, n % 1001));
                }
            });
            let mut previous = None;
            let mut gains = [0; 2];
            loop {
                if let Some(version) = control.pending_levels(previous, &mut gains) {
                    let pairs = version / 2;
                    assert_eq!(gains[0], ((pairs + version % 2) % 1001) as u32);
                    assert_eq!(gains[1], (pairs % 1001) as u32);
                    previous = Some(version);
                }
                if writer.is_finished() {
                    break;
                }
            }
            writer.join().unwrap();
            assert_eq!(control.pending_levels(None, &mut gains), Some(100_000));
            assert_eq!(gains, [50_000 % 1001; 2]);
        });
    }

    #[test]
    fn mixer_reports_restore_levels_and_validate_every_control_and_meter() {
        let control = Control::new(&[600, 200]);
        for edit in [
            Edit::Mute(true),
            Edit::Solo(true),
            Edit::Invert(true),
            Edit::Route(1, true),
            Edit::Balance(-350),
            Edit::PreFader(3, true),
            Edit::Fader(840),
        ] {
            let request = Request::Edit(0, edit);
            assert_eq!(Request::decode(&request.encode()), Some(request));
            assert!(control.edit(0, edit));
        }
        let before = control.snapshot(true);
        for invalid in [
            Edit::Balance(-1001),
            Edit::Fader(1001),
            Edit::Route(4, false),
            Edit::PreFader(4, true),
        ] {
            assert_eq!(Request::decode(&Request::Edit(1, invalid).encode()), None);
            assert!(!control.edit(0, invalid));
        }
        assert!(!control.edit(2, Edit::Mute(true)));
        assert_eq!(before, control.snapshot(true));
        let old = Snapshot::parse(&control.report()).unwrap();
        assert_eq!(old.gains, [0, 0]);
        let state = Snapshot::parse(&before).unwrap();
        assert_eq!(state.gains, [840, 200]);
        assert!(state.strips[0].muted() && state.strips[0].solo());
        assert_eq!(state.strips[0].balance(), -350);
        assert_eq!(state.strips[0].pre_fader(), 8);
        assert!(control.edit(0, Edit::Mute(false)));
        assert_eq!(Snapshot::parse(&control.report()).unwrap().gains, [840, 0]);
        for bad in [
            "",
            "400:0",
            "34a:0, c8:7fc00000",
            "ffffffff:0, c8:0",
            "34a:0, c8:0, c8:0",
        ] {
            let base = before.split_once(" strips=[").unwrap().0;
            assert!(Snapshot::parse(&format!("{base} strips=[{bad}]")).is_err());
        }
        let many = Control::new(&[1000; 64]);
        let reply = many.snapshot(true);
        assert!(reply.len() < LIMIT);
        assert_eq!(Snapshot::parse(&reply).unwrap().strips.len(), 64);
    }

    #[test]
    fn check_wire_inputs_before_dispatch() {
        let request = Request::Level(1, 500);
        let data = request.encode();
        assert_eq!(Request::decode(&data), Some(request));
        for n in 0..REQUEST {
            assert!(Request::decode(&data[..n]).is_none());
        }
        assert_eq!(Request::decode(&[0; 64]), None);
        assert_eq!(Request::decode(&Request::Level(0, 1001).encode()), None);
        let control = Control::new(&[500, 500]);
        assert!(!control.apply(2, 1));
        assert_eq!(control.sequence.load(Relaxed), 0);
        assert!(control.apply(1, 0));
        assert_eq!(control.levels[1].load(Relaxed), 0);
    }
}
