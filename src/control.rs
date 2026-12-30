//! Local stage-1 IPC. No paths, PCM, device activation or network operations on this channel.
use std::{
    io::{Error, ErrorKind, Result},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::atomic::{
        AtomicBool, AtomicU32, AtomicU64,
        Ordering::{Acquire, Relaxed, Release, SeqCst},
    },
    sync::{Arc, Mutex},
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
    pub(crate) patch: crate::patch::Patchbay,
    board: Mutex<Arc<Board>>,
    monitor: AtomicU32,
    pub(crate) input_peaks: Box<[AtomicU32]>,
    pub(crate) clocks: Box<[crate::clock::Meter]>,
}

/// Published targets and meters for a single immutable mapping of IDs to rows.
/// The controller owns one handle. The worker only exchanges prebuilt handles.
struct Board {
    ids: Vec<u32>,
    next: u32,
    width: usize,
    levels: Box<[AtomicU32]>,
    peaks: Box<[AtomicU32]>,
}

impl Board {
    fn slot(&self, id: u32) -> Option<usize> {
        self.ids.binary_search(&id).ok()
    }

    fn bus(&self, id: u32) -> Option<&[AtomicU32]> {
        let start = self.slot(id)? * self.width;
        Some(&self.levels[start..start + self.width])
    }

    fn master(&self, id: u32) -> Option<&AtomicU32> {
        self.levels
            .get(self.ids.len() * self.width + self.slot(id)?)
    }

    fn navigation(&self, dest: u32, source: Option<u32>) -> [i32; 5] {
        let near = |id: u32, skip: Option<u32>| {
            let i = self.slot(id).unwrap();
            let prev = self.ids[..i].iter().rev().find(|&&v| Some(v) != skip);
            let next = self.ids[i + 1..].iter().find(|&&v| Some(v) != skip);
            (
                prev.map_or(-1, |&v| v as i32),
                next.map_or(-1, |&v| v as i32),
            )
        };
        let (prev, next) = near(dest, None);
        let first = if dest == 0 { self.ids[1] } else { 0 };
        let (back, ahead) = near(source.unwrap_or(first), Some(dest));
        [prev, next, back, ahead, first as i32]
    }

    fn resized(&self, remove: Option<u32>) -> Option<Arc<Self>> {
        let mut ids = self.ids.clone();
        let mut next = self.next;
        if let Some(bus) = remove {
            ids.remove(self.slot(bus)?);
        } else {
            if next >= i32::MAX as u32 {
                return None;
            }
            ids.push(next);
            next += 1;
        }
        let mut levels = Vec::new();
        levels
            .try_reserve_exact(ids.len().checked_mul(self.width + 1)?)
            .ok()?;
        for &id in &ids {
            if let Some(row) = self.bus(id) {
                levels.extend(row.iter().map(|v| AtomicU32::new(v.load(SeqCst))));
            } else {
                let muted = Strip::new(1000)?.edit(Edit::Mute(true))?.word();
                levels.extend((0..self.width).map(|_| AtomicU32::new(muted)));
            }
        }
        levels.extend(
            ids.iter()
                .map(|&id| AtomicU32::new(self.master(id).map_or(1000, |v| v.load(SeqCst)))),
        );
        let peaks = ids.iter().map(|_| AtomicU32::new(0)).collect();
        Some(Arc::new(Self {
            ids,
            next,
            width: self.width,
            levels: levels.into(),
            peaks,
        }))
    }
}

pub(crate) struct Live {
    board: Arc<Board>,
    targets: Vec<u32>,
    pub monitor: usize,
}

impl Live {
    fn new(board: &Arc<Board>, monitor: u32) -> Option<Self> {
        Some(Self {
            monitor: board.slot(monitor)?,
            targets: board.levels.iter().map(|v| v.load(SeqCst)).collect(),
            board: board.clone(),
        })
    }

    pub fn peaks(&self) -> &[AtomicU32] {
        &self.board.peaks
    }

    pub fn update(
        &mut self,
        control: &Control,
        mixer: &mut crate::mix::Mixer,
        applied: Option<u64>,
        ramp: usize,
    ) -> Result<Option<u64>> {
        let Some(mut version) = control.copy_levels(&self.board, applied, &mut self.targets) else {
            if let Some(current) = applied {
                control.patch.apply(&mut mixer.routing, current, ramp);
            }
            return Ok(applied);
        };
        if let Some((ticket, change)) = control.patch.apply(&mut mixer.routing, version, ramp) {
            // Edits accepted after staging belong to the new bank. Read those on
            // the next pass instead of claiming them against the previous layout.
            version = ticket;
            mixer
                .rows
                .install(&mut change.rows, &change.from, self.board.width);
            std::mem::swap(self, &mut change.prepared);
        }
        mixer
            .apply_mix(&self.targets, ramp)
            .map_err(|_| ErrorKind::InvalidData)?;
        control.applied.store(version as u32, Release);
        Ok(Some(version))
    }
}

/// Both old and new storage remain owned until the controller reclaims a retired plan.
pub(crate) struct Resize {
    prepared: Live,
    from: Vec<Option<usize>>,
    rows: crate::mix::Rows,
}

impl Resize {
    pub fn buses(&self) -> usize {
        self.from.len()
    }
}

impl Control {
    pub fn new(gains: &[u32]) -> Self {
        Self::with_buses(gains, 1).expect("main bus")
    }

    pub fn with_buses(gains: &[u32], buses: usize) -> Result<Self> {
        if buses > i32::MAX as usize
            || buses == 0
            || (buses > 1 && gains.is_empty())
            || gains.iter().any(|&g| g > 1000)
        {
            return Err(ErrorKind::InvalidInput.into());
        }
        let count = gains
            .len()
            .checked_mul(buses)
            .and_then(|n| n.checked_add(buses))
            .ok_or(ErrorKind::InvalidInput)?;
        let mut levels = Vec::new();
        levels
            .try_reserve_exact(count)
            .map_err(|_| ErrorKind::OutOfMemory)?;
        for bus in 0..buses {
            for &gain in gains {
                let mut strip = Strip::new(gain).unwrap();
                if bus != 0 {
                    strip = strip.edit(Edit::Mute(true)).unwrap();
                }
                levels.push(AtomicU32::new(strip.word()));
            }
        }
        // Append one stereo master per destination to the same revision as its sends.
        levels.extend((0..buses).map(|_| AtomicU32::new(1000)));
        Ok(Self {
            stop: false.into(),
            frames: 0.into(),
            peak: 0.into(),
            xruns: 0.into(),
            gaps: 0.into(),
            applied: 0.into(),
            sequence: 0.into(),
            patch: Default::default(),
            board: Mutex::new(Arc::new(Board {
                ids: (0..buses as u32).collect(),
                next: buses as u32,
                width: gains.len(),
                levels: levels.into_boxed_slice(),
                peaks: (0..buses).map(|_| AtomicU32::new(0)).collect(),
            })),
            monitor: AtomicU32::new(u32::MAX),
            input_peaks: gains.iter().map(|_| AtomicU32::new(0)).collect(),
            clocks: gains
                .iter()
                .map(|_| crate::clock::Meter::default())
                .collect(),
        })
    }
    pub(crate) fn bind_monitor(&self, id: usize) -> bool {
        let board = self.board.lock().unwrap();
        let Ok(id) = u32::try_from(id) else {
            return false;
        };
        if board.slot(id).is_none() {
            return false;
        }
        self.monitor.store(id, SeqCst);
        true
    }

    pub(crate) fn clear_peaks(&self) {
        for meter in self
            .input_peaks
            .iter()
            .chain(self.board.lock().unwrap().peaks.iter())
        {
            meter.store(0, Relaxed);
        }
    }

    /// Lock the controller only before starting the stream, including recovery.
    pub(crate) fn prepare(
        &self,
        build: impl FnOnce(usize) -> Result<crate::mix::Mixer>,
    ) -> Result<(crate::mix::Mixer, Live)> {
        let board = self.board.lock().unwrap();
        let count = board.ids.len();
        let mut mixer = build(count)?;
        self.patch
            .restore(count, &mut mixer.routing)
            .map_err(|_| ErrorKind::InvalidData)?;
        let state = Live::new(&board, self.monitor.load(SeqCst)).ok_or(ErrorKind::InvalidInput)?;
        Ok((mixer, state))
    }

    fn resize(&self, remove: Option<u32>) -> String {
        let mut board = self.board.lock().unwrap();
        let monitor = self.monitor.load(SeqCst);
        if board.width == 0 || remove == Some(0) || remove == Some(monitor) || monitor == u32::MAX {
            return "invalid request".into();
        }
        let Some(next) = board.resized(remove) else {
            return "invalid request".into();
        };
        let Ok(rows) = crate::mix::Rows::prepare(board.width, next.ids.len()) else {
            return "invalid request".into();
        };
        let change = Resize {
            prepared: Live::new(&next, monitor).unwrap(),
            from: next.ids.iter().map(|&id| board.slot(id)).collect(),
            rows,
        };
        let removed = remove.and_then(|id| board.slot(id));
        if let Err(error) = self.patch.resize(change, removed, &self.sequence) {
            return match error {
                crate::patch::Rejected::Busy => "routing transition",
                _ => "invalid request",
            }
            .into();
        }
        let selected = if remove.is_some() { 0 } else { board.next };
        *board = next;
        drop(board);
        self.bus_snapshot(selected, true)
    }

    #[cfg(test)]
    fn level_count(&self) -> usize {
        self.board.lock().unwrap().levels.len()
    }

    #[cfg(test)]
    fn pending_levels(&self, applied: Option<u64>, scratch: &mut [u32]) -> Option<u64> {
        self.copy_levels(&self.board.lock().unwrap(), applied, scratch)
    }

    /// One bounded pass on the audio thread. Ignore scratch on None.
    /// All sequence and level operations use the same total order. A write
    /// overlapping the copy leaves an odd or changed sequence at validation.
    fn copy_levels(&self, board: &Board, applied: Option<u64>, scratch: &mut [u32]) -> Option<u64> {
        let start = self.sequence.load(SeqCst);
        let revision = start / 2;
        if start & 1 != 0 || applied == Some(revision) || scratch.len() != board.levels.len() {
            return None;
        }
        for (gain, value) in scratch.iter_mut().zip(&board.levels) {
            *gain = value.load(SeqCst);
        }
        (self.sequence.load(SeqCst) == start).then_some(revision)
    }

    fn apply(&self, port: u32, gain: u32) -> bool {
        self.edit(port, Edit::Fader(gain))
    }

    fn edit(&self, port: u32, command: Edit) -> bool {
        self.edit_bus(0, port, command)
    }

    fn edit_bus(&self, bus: u32, port: u32, command: Edit) -> bool {
        let board = self.board.lock().unwrap();
        let Some(value) = board.bus(bus).and_then(|row| row.get(port as usize)) else {
            return false;
        };
        self.publish(value, command)
    }

    fn edit_master(&self, bus: u32, command: Edit) -> bool {
        if self.input_peaks.is_empty() || !matches!(command, Edit::Fader(_) | Edit::Mute(_)) {
            return false;
        }
        self.board
            .lock()
            .unwrap()
            .master(bus)
            .is_some_and(|value| self.publish(value, command))
    }

    fn publish(&self, value: &AtomicU32, command: Edit) -> bool {
        let Some(next) = Strip::from_word(value.load(SeqCst)).and_then(|s| s.edit(command)) else {
            return false;
        };
        self.sequence.fetch_add(1, SeqCst);
        value.store(next.word(), SeqCst);
        self.sequence.fetch_add(1, SeqCst);
        true
    }

    /// Copy published diagnostics only. Port indices belong to the current graph.
    pub fn input_clock(&self, port: u32) -> Option<String> {
        self.clocks
            .get(port as usize)
            .map(|meter| meter.report(port))
    }

    pub fn report(&self) -> String {
        self.snapshot(false)
    }

    fn snapshot(&self, extended: bool) -> String {
        self.bus_snapshot(0, extended)
    }

    // Only the serialized IPC writer formats this page. Never collect a graph on the audio thread.
    fn topology(&self, revision: u32, offset: u32) -> String {
        use std::fmt::Write;
        let board = self.board.lock().unwrap();
        if (self.sequence.load(SeqCst) / 2) as u32 != revision {
            return "routing transition".into();
        }
        self.patch.with_links(|links| {
            let nodes = board.ids.len();
            let total = nodes + links.len();
            if total > u32::MAX as usize || offset as usize >= total {
                return "invalid request".into();
            }
            let mut reply = format!("graph={revision}:{offset}:{nodes}:{}", links.len());
            // Two decimal i32 IDs, a delimiter and a space occupy at most 22 bytes.
            for index in (offset as usize..total).take(GRAPH_PAGE) {
                if index < nodes {
                    write!(reply, " {}", board.ids[index]).unwrap();
                } else {
                    let (src, dst) = links[index - nodes];
                    write!(reply, " {}>{}", board.ids[src], board.ids[dst]).unwrap();
                }
            }
            reply
        })
    }

    // Inspect a single crosspoint so the fixed wire bound never limits the bus count.
    fn feed(&self, dest: u32, source: u32, desired: Option<bool>) -> String {
        use crate::patch::Rejected;
        let board = self.board.lock().unwrap();
        let count = board.ids.len();
        let (Some(src), Some(dst)) = (board.slot(source), board.slot(dest)) else {
            return "invalid request".into();
        };
        if self.input_peaks.is_empty() {
            return "invalid request".into();
        }
        if let Some(on) = desired {
            match self.patch.edit(count, src, dst, on, &self.sequence) {
                Ok(()) => {}
                Err(Rejected::Unknown) => return "invalid request".into(),
                Err(Rejected::Feedback) => return "routing cycle".into(),
                Err(Rejected::Busy) => return "routing transition".into(),
            }
        }
        let flag = u8::from(self.patch.connected(src, dst));
        drop(board);
        format!(
            "feed={source}:{flag} {}",
            self.describe(dest, true, Some(source))
        )
    }

    fn bus_snapshot(&self, bus: u32, extended: bool) -> String {
        self.describe(bus, extended, None)
    }

    fn describe(&self, bus: u32, extended: bool, source: Option<u32>) -> String {
        let board = self.board.lock().unwrap();
        let Some(row) = board.bus(bus) else {
            return "invalid request".to_owned();
        };
        // Only the IPC writer or the controller after worker shutdown formats replies.
        let strips: Vec<_> = row.iter().map(|l| l.load(SeqCst)).collect();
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
            f32::from_bits(if bus == 0 {
                self.peak.load(Relaxed)
            } else {
                board.peaks[board.slot(bus).unwrap()].load(Relaxed)
            }),
            self.xruns.load(Relaxed),
            self.gaps.load(Relaxed),
            (self.sequence.load(SeqCst) / 2) as u32,
            self.applied.load(Acquire),
            gains
        );
        if extended {
            use std::fmt::Write;
            if board.ids.len() > 1 {
                write!(reply, " bus={bus} buses={}", board.ids.len()).unwrap();
                if board.ids.last().copied() != Some(board.ids.len() as u32 - 1) {
                    let around = board.navigation(bus, source);
                    write!(
                        reply,
                        " nav={}:{}:{}:{}:{}",
                        around[0], around[1], around[2], around[3], around[4]
                    )
                    .unwrap();
                }
            }
            if bus != 0 {
                if self.monitor.load(SeqCst) == bus {
                    reply.push_str(" hold=monitor");
                } else if self.patch.references(board.slot(bus).unwrap()) {
                    reply.push_str(" hold=send");
                }
            }
            let master = board.master(bus).unwrap().load(SeqCst);
            if master != 1000 {
                write!(reply, " master={master}").unwrap();
            }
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
const GRAPH_PAGE: usize = (LIMIT - 64) / 22;

/// Stable bus IDs and directed stereo sends accepted together at one revision.
#[derive(Debug, Default, PartialEq)]
pub struct Topology {
    pub buses: Vec<u32>,
    pub sends: Vec<(u32, u32)>,
}

impl Topology {
    /// Read on a client worker. A concurrent edit invalidates the entire walk.
    pub fn fetch(pid: u32, revision: u32, buses: u32) -> Result<Self> {
        Self::read(revision, buses, |request| send(pid, request))
    }

    fn read(
        revision: u32,
        buses: u32,
        mut query: impl FnMut(Request) -> Result<String>,
    ) -> Result<Self> {
        let invalid = || Error::from(ErrorKind::InvalidData);
        let mut graph = Self::default();
        let mut unique = std::collections::HashSet::new();
        let mut expected = None;
        let mut offset = 0;
        loop {
            let wire = query(Request::Topology(revision, offset))?;
            if wire.len() > LIMIT {
                return Err(invalid());
            }
            let mut fields = wire.split_ascii_whitespace();
            let header = fields
                .next()
                .and_then(|s| s.strip_prefix("graph="))
                .ok_or_else(invalid)?;
            let mut words = header.split(':');
            let mut word = || {
                words
                    .next()
                    .and_then(|w| w.parse::<u32>().ok())
                    .ok_or_else(invalid)
            };
            let (rev, start, nodes, edges) = (word()?, word()?, word()?, word()?);
            let total = nodes.checked_add(edges).ok_or_else(invalid)?;
            if words.next().is_some()
                || rev != revision
                || start != offset
                || nodes != buses
                || nodes == 0
                || nodes > i32::MAX as u32
                || offset >= total
                || expected.is_some_and(|n| n != total)
            {
                return Err(invalid());
            }
            expected = Some(total);
            // Never reserve based on a peer's declared counts.
            let end = offset.saturating_add(GRAPH_PAGE as u32).min(total);
            for index in offset..end {
                let field = fields.next().ok_or_else(invalid)?;
                if index < nodes {
                    let id = field.parse::<u32>().map_err(|_| invalid())?;
                    if id > i32::MAX as u32
                        || (index == 0 && id != 0)
                        || graph.buses.last().is_some_and(|&last| id <= last)
                    {
                        return Err(invalid());
                    }
                    graph.buses.push(id);
                } else {
                    let (a, b) = field.split_once('>').ok_or_else(invalid)?;
                    let endpoint = |v: &str| {
                        let id = v.parse::<u32>().map_err(|_| invalid())?;
                        graph.buses.binary_search(&id).map_err(|_| invalid())?;
                        Ok::<_, Error>(id)
                    };
                    let pair = (endpoint(a)?, endpoint(b)?);
                    if pair.0 == pair.1 || !unique.insert(pair) {
                        return Err(invalid());
                    }
                    graph.sends.push(pair);
                }
            }
            if fields.next().is_some() {
                return Err(invalid());
            }
            if end == total {
                return Ok(graph);
            }
            offset = end;
        }
    }
}

/// Reason the selected auxiliary cannot be removed. The server also validates
/// the live graph again on confirmation, including any fade still in progress.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum RemovalGuard {
    Monitor,
    Send,
}

#[derive(Debug, PartialEq)]
pub struct Snapshot {
    pub frames: u64,
    pub peak: f32,
    pub xruns: u64,
    pub gaps: u64,
    pub revision: u32,
    pub applied: u32,
    pub gains: Vec<u32>,
    pub bus: u32,
    pub buses: u32,
    /// Previous/next destination, previous/next source and first eligible source.
    pub navigation: [i32; 5],
    pub removal_guard: Option<RemovalGuard>,
    pub master: Strip,
    pub feed: Option<(u32, bool)>,
    pub strips: Vec<Strip>,
    pub inputs: Vec<f32>,
}

impl Snapshot {
    pub fn parse(wire: &str) -> Result<Self> {
        let fail = || Error::from(ErrorKind::InvalidData);
        if wire.len() > LIMIT {
            return Err(fail());
        }
        let (wire, feed) = if let Some(tail) = wire.strip_prefix("feed=") {
            let (pair, wire) = tail.split_once(' ').ok_or_else(fail)?;
            let (src, state) = pair.split_once(':').ok_or_else(fail)?;
            let src = src.parse::<u32>().map_err(|_| fail())?;
            let on = match state {
                "0" => false,
                "1" => true,
                _ => return Err(fail()),
            };
            (wire, Some((src, on)))
        } else {
            (wire, None)
        };
        let (wire, details) = match wire.split_once(" strips=[") {
            Some((base, tail)) => (base, Some(tail.strip_suffix(']').ok_or_else(fail)?)),
            None => (wire, None),
        };
        let (wire, master) = match wire.split_once(" master=") {
            Some((base, raw)) if details.is_some() => {
                let word = raw.parse::<u32>().map_err(|_| fail())?;
                (base, Strip::from_master(word).ok_or_else(fail)?)
            }
            None => (wire, Strip::new(1000).unwrap()),
            _ => return Err(fail()),
        };
        let (wire, removal_guard) = match wire.split_once(" hold=") {
            Some((base, "monitor")) => (base, Some(RemovalGuard::Monitor)),
            Some((base, "send")) => (base, Some(RemovalGuard::Send)),
            None => (wire, None),
            _ => return Err(fail()),
        };
        let (wire, sparse) = match wire.split_once(" nav=") {
            Some((base, raw)) if base.contains(" bus=") => {
                let items: Vec<_> = raw
                    .split(':')
                    .map(str::parse::<i32>)
                    .collect::<std::result::Result<_, _>>()
                    .map_err(|_| fail())?;
                let nav: [i32; 5] = items.try_into().map_err(|_| fail())?;
                if nav.iter().any(|&v| v < -1) || nav[4] < 0 {
                    return Err(fail());
                }
                (base, Some(nav))
            }
            None => (wire, None),
            _ => return Err(fail()),
        };
        let (wire, bus, buses) = if let Some((base, info)) = wire.split_once(" bus=") {
            let (index, count) = info.split_once(" buses=").ok_or_else(fail)?;
            let index = index.parse::<u32>().map_err(|_| fail())?;
            let count = count.parse::<u32>().map_err(|_| fail())?;
            if count == 0
                || index >= i32::MAX as u32
                || (sparse.is_none() && index >= count)
                || count > i32::MAX as u32
                || details.is_none()
            {
                return Err(fail());
            }
            (base, index, count)
        } else {
            (wire, 0, 1)
        };
        if feed.is_some_and(|(src, on)| {
            (sparse.is_none() && src >= buses)
                || src >= i32::MAX as u32
                || (src == bus && on)
                || details.is_none()
        }) {
            return Err(fail());
        }
        if removal_guard.is_some() && bus == 0 {
            return Err(fail());
        }
        if let Some([prev, next, back, ahead, first]) = sparse {
            let dest = bus as i32;
            let src = feed.map_or(first, |(id, _)| id as i32);
            if buses < 2
                || first == dest
                || (dest > 0 && first != 0)
                || (dest == 0 && (first != next || prev != -1))
                || (dest > 0 && (prev < 0 || prev >= dest))
                || (next != -1 && next <= dest)
                || (back != -1 && (back >= src || back == dest))
                || (ahead != -1 && (ahead <= src || ahead == dest))
            {
                return Err(fail());
            }
        }
        let navigation = sparse.unwrap_or_else(|| {
            let id = bus as i32;
            let first = if buses == 1 { -1 } else { i32::from(bus == 0) };
            let src = feed.map_or(first, |(s, _)| s as i32);
            let step = |v: i32, offset: i32, skip: bool| {
                let mut n = v + offset;
                if skip && n == id {
                    n = n.saturating_add(offset);
                }
                if (0..buses as i32).contains(&n) {
                    n
                } else {
                    -1
                }
            };
            [
                step(id, -1, false),
                step(id, 1, false),
                step(src, -1, true),
                step(src, 1, true),
                first,
            ]
        });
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
            bus,
            buses,
            navigation,
            removal_guard,
            feed,
            master,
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
    View(u32),
    AddBus,
    RemoveBus(u32),
    Clock(u32),
    /// Destination, source and requested state. None reads a single connection.
    Feed(u32, u32, Option<bool>),
    /// Accepted revision and flat offset into bus IDs followed by directed sends.
    Topology(u32, u32),
    Master(u32, Edit),
    Send(u32, u32, Edit),
    Stop,
}

impl Request {
    pub fn encode(self) -> [u8; REQUEST] {
        let (kind, port, value) = match self {
            Self::Status => (0u32, 0u32, 0u32),
            Self::Level(i, g) => (1, i, g),
            Self::Stop => (2, 0, 0),
            Self::Mixer => (3, 0, 0),
            Self::View(bus) => (17, bus, 0),
            Self::AddBus => (24, 0, 0),
            Self::RemoveBus(id) => (25, id, 0),
            Self::Clock(port) => (18, port, 0),
            Self::Feed(dst, src, None) => (21, dst, src),
            Self::Topology(revision, offset) => (26, revision, offset),
            Self::Feed(dst, src, Some(true)) => (22, dst, src),
            Self::Feed(dst, src, Some(false)) => (23, dst, src),
            Self::Master(bus, Edit::Fader(n @ 0..=1000)) => (19, bus, n),
            Self::Master(bus, Edit::Mute(on)) => (20, bus, on.into()),
            Self::Master(..) => (u32::MAX, 0, 0),
            Self::Send(bus, port, edit) => {
                let (op, n) = edit.words();
                if port <= u16::MAX as u32 && (4..=16).contains(&op) {
                    (0x100 + op, bus, (port << 16) | n)
                } else {
                    (u32::MAX, 0, 0)
                }
            }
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
            (17, bus, 0) => Some(Self::View(bus)),
            (24, 0, 0) => Some(Self::AddBus),
            (25, id, 0) => Some(Self::RemoveBus(id)),
            (18, port, 0) => Some(Self::Clock(port)),
            (19, bus, gain @ 0..=1000) => Some(Self::Master(bus, Edit::Fader(gain))),
            (20, bus, flag @ 0..=1) => Some(Self::Master(bus, Edit::Mute(flag != 0))),
            (21, dst, src) => Some(Self::Feed(dst, src, None)),
            (26, revision, offset) => Some(Self::Topology(revision, offset)),
            (22, dst, src) => Some(Self::Feed(dst, src, Some(true))),
            (23, dst, src) => Some(Self::Feed(dst, src, Some(false))),
            (kind @ 0x104..=0x110, bus, packed) => Edit::decode(kind - 0x100, packed & 0xffff)
                .map(|edit| Self::Send(bus, packed >> 16, edit)),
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
            Some(Request::AddBus) => control.resize(None),
            Some(Request::RemoveBus(id)) => control.resize(Some(id)),
            Some(Request::View(bus)) => control.bus_snapshot(bus, true),
            Some(Request::Feed(dst, src, on)) => control.feed(dst, src, on),
            Some(Request::Topology(revision, offset)) => control.topology(revision, offset),
            Some(Request::Clock(port)) => control
                .input_clock(port)
                .unwrap_or_else(|| "invalid request".to_owned()),
            Some(Request::Master(bus, edit)) if control.edit_master(bus, edit) => {
                control.bus_snapshot(bus, true)
            }
            Some(Request::Send(bus, i, edit)) if control.edit_bus(bus, i, edit) => {
                control.bus_snapshot(bus, true)
            }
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
        if answer == "routing cycle" {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "This bus send would create a routing cycle",
            ));
        }
        if answer == "routing transition" {
            return Err(Error::new(
                ErrorKind::WouldBlock,
                "Routing change in progress. Retry shortly.",
            ));
        }
        if answer == "invalid request" {
            return Err(ErrorKind::InvalidInput.into());
        }
        Ok(answer.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adopt(c: &Control, m: &mut crate::mix::Mixer, ramp: usize) -> u64 {
        let mut targets = vec![0; c.level_count()];
        let revision = c.pending_levels(None, &mut targets).unwrap();
        m.apply_mix(&targets, 1).unwrap();
        c.patch.apply(&mut m.routing, revision, ramp);
        c.applied.store(revision as u32, Release);
        revision
    }

    #[test]
    fn topology_pages_follow_stable_ids_and_reject_partial_graphs() {
        let count = GRAPH_PAGE + 4;
        let c = Control::with_buses(&[1000], count).unwrap();
        assert!(c.bind_monitor(0));
        let (mut mixer, mut live) = c
            .prepare(|n| {
                crate::mix::Mixer::with_buses(&[8], n).map_err(|_| ErrorKind::InvalidData.into())
            })
            .unwrap();
        let mut last = live.update(&c, &mut mixer, None, 1).unwrap();
        let revision = Snapshot::parse(&c.resize(Some(1))).unwrap().revision;
        last = live.update(&c, &mut mixer, last, 1).unwrap();
        mixer.enqueue(0, None, 2, 1).unwrap();
        mixer.render(&mut [0.; 2]).unwrap();
        live.update(&c, &mut mixer, last, 1).unwrap();
        let src = (count - 1) as u32;
        let target = Snapshot::parse(&c.feed(2, src, Some(true))).unwrap();
        assert_eq!(
            c.topology(revision, GRAPH_PAGE as u32),
            "routing transition"
        );
        assert_eq!(c.topology(target.revision, count as u32), "invalid request");
        let mut pages = 0;
        let graph = Topology::read(target.revision, target.buses, |request| {
            let Some(Request::Topology(rev, offset)) = Request::decode(&request.encode()) else {
                panic!("topology request did not round-trip");
            };
            let page = c.topology(rev, offset);
            assert!(page.len() <= LIMIT);
            pages += 1;
            Ok(page)
        })
        .unwrap();
        assert_eq!(pages, 2);
        assert_eq!(
            graph.buses,
            (0..=src).filter(|&i| i != 1).collect::<Vec<_>>()
        );
        assert_eq!(graph.sends, [(src, 2)]);
        assert_eq!(
            Snapshot::parse(&c.snapshot(true)).unwrap().revision,
            target.revision
        );
    }

    #[test]
    fn topology_decoder_checks_scope_counts_and_endpoints() {
        for data in [
            "graph=2:0:2:0 0 1",
            "graph=1:1:2:0 0 1",
            "graph=1:0:3:0 0 1 2",
            "graph=1:0:2:0 1 2",
            "graph=1:0:2:0 0 0",
            "graph=1:0:2:0 0 2147483648",
            "graph=1:0:2:0 0",
            "graph=1:0:2:0 0 1 2",
            "graph=1:0:2:1 0 2 1>2",
            "graph=1:0:2:1 0 2 2>2",
            "graph=1:0:2:2 0 2 0>2 0>2",
            "graph=1:0:2:4294967295 0 1",
            "graph=1:0:2:0:0 0 1",
            "invalid request",
        ] {
            assert!(
                Topology::read(1, 2, |_| Ok(data.to_owned())).is_err(),
                "{data}"
            );
        }
    }

    #[test]
    fn sparse_ids_survive_removal_coalesced_edits_and_reopen() {
        use crate::mix::Mixer;
        for request in [Request::AddBus, Request::RemoveBus(2)] {
            assert_eq!(Request::decode(&request.encode()), Some(request));
            let mut malformed = request.encode();
            malformed[12] = 1;
            assert_eq!(Request::decode(&malformed), None);
        }
        let c = Control::with_buses(&[1000], 4).unwrap();
        assert!(c.bind_monitor(3));
        let monitored = c.bus_snapshot(3, true);
        assert_eq!(
            Snapshot::parse(&monitored).unwrap().removal_guard,
            Some(RemovalGuard::Monitor)
        );
        for invalid in ["hold=other", "hold=send hold=monitor", "hold="] {
            assert!(Snapshot::parse(&monitored.replace("hold=monitor", invalid)).is_err());
        }
        assert!(Snapshot::parse(&monitored.replace("bus=3 buses=4", "bus=0 buses=4")).is_err());
        let open = || {
            c.prepare(|count| {
                Mixer::with_buses(&[32], count).map_err(|_| ErrorKind::InvalidData.into())
            })
            .unwrap()
        };
        let (mut m, mut live) = open();
        let mut last = live.update(&c, &mut m, None, 1).unwrap();
        let input = [0.5, -0.25];
        let mut out = [0.; 2];
        let frame = |m: &mut Mixer, live: &Live, out: &mut [f32]| {
            m.enqueue(0, Some(&input), 2, 1).unwrap();
            m.render_bus(out, live.monitor).unwrap();
        };
        assert_eq!(
            Snapshot::parse(&c.feed(3, 0, Some(true))).unwrap().revision,
            1
        );
        last = live.update(&c, &mut m, last, 1).unwrap();
        frame(&mut m, &live, &mut out);
        assert_eq!(out, input);
        last = live.update(&c, &mut m, last, 1).unwrap();
        for id in [0, 3, 99] {
            assert_eq!(c.resize(Some(id)), "invalid request");
        }
        assert!(c.edit_master(3, Edit::Fader(500)));
        last = live.update(&c, &mut m, last, 4).unwrap();
        frame(&mut m, &live, &mut out);
        assert_eq!(out, [0.4375, -0.21875]);
        // Retain queued samples across compaction and preserve the playback ID.
        m.enqueue(0, Some(&input), 2, 1).unwrap();
        let removed = Snapshot::parse(&c.resize(Some(1))).unwrap();
        assert_eq!((removed.bus, removed.buses, removed.revision), (0, 3, 3));
        assert_eq!(removed.navigation, [-1, 2, -1, 3, 2]);
        assert_eq!(
            Snapshot::parse(&c.bus_snapshot(3, true))
                .unwrap()
                .removal_guard,
            Some(RemovalGuard::Monitor)
        );
        for invalid in ["-1:2:-1:3:0", "-1:2:-1:2:2", "-1:2:3:4", "-2:2:-1:3:2"] {
            let wire = c.bus_snapshot(0, true).replace("-1:2:-1:3:2", invalid);
            assert!(Snapshot::parse(&wire).is_err());
        }
        assert_eq!(c.resize(None), "routing transition");
        assert!(!c.edit_bus(1, 0, Edit::Mute(false)));
        assert!(c.edit_master(2, Edit::Fader(375)));
        last = live.update(&c, &mut m, last, 4).unwrap();
        assert_eq!((live.monitor, last), (2, Some(3)));
        m.render_bus(&mut out, live.monitor).unwrap();
        assert_eq!(out, [0.375, -0.1875]);
        last = live.update(&c, &mut m, last, 4).unwrap();
        assert_eq!(last, Some(4));
        frame(&mut m, &live, &mut out);
        assert_eq!(out, [0.3125, -0.15625]);
        let added = Snapshot::parse(&c.resize(None)).unwrap();
        assert_eq!((added.bus, added.buses), (4, 4));
        assert!(added.strips[0].muted());
        assert_eq!(added.navigation, [3, -1, -1, 2, 0]);
        last = live.update(&c, &mut m, last, 4).unwrap();
        frame(&mut m, &live, &mut out);
        assert_eq!(out, [0.25, -0.125]);
        assert_eq!(last, Some(5));
        let row = Snapshot::parse(&c.feed(3, 0, None)).unwrap();
        assert_eq!(
            (row.bus, row.feed, row.master.gain()),
            (3, Some((0, true)), 500)
        );
        assert_eq!(row.navigation, [2, 4, -1, 2, 0]);
        assert_eq!(c.feed(2, 1, Some(true)), "invalid request");
        assert_eq!(c.bus_snapshot(1, true), "invalid request");
        let (mut reopened, mut restored) = open();
        restored.update(&c, &mut reopened, None, 1).unwrap();
        frame(&mut reopened, &restored, &mut out);
        assert_eq!(out, [0.25, -0.125]);
        assert!(c.resize(Some(4)).contains("buses=3"));
        assert_eq!(c.resize(Some(4)), "invalid request");
    }

    #[test]
    fn linked_bus_is_guarded_on_both_ends_and_late_removal_is_rejected() {
        let c = Control::with_buses(&[1000], 4).unwrap();
        assert!(c.bind_monitor(0));
        let guard = |id| {
            Snapshot::parse(&c.bus_snapshot(id, true))
                .unwrap()
                .removal_guard
        };
        assert_eq!(guard(1), None);
        Snapshot::parse(&c.feed(2, 1, Some(true))).unwrap();
        assert_eq!(guard(1), Some(RemovalGuard::Send));
        assert_eq!(guard(2), Some(RemovalGuard::Send));
        assert_eq!(guard(3), None);
        let before = c.snapshot(true);
        assert!(Snapshot::parse(&c.resize(Some(2))).is_err());
        assert_eq!(before, c.snapshot(true));
    }

    #[test]
    fn removing_a_patched_bus_requires_a_completed_disconnect() {
        let c = Control::with_buses(&[1000], 2).unwrap();
        assert!(c.bind_monitor(0));
        let (mut m, mut live) = c
            .prepare(|n| Ok(crate::mix::Mixer::with_buses(&[8], n).unwrap()))
            .unwrap();
        let mut revision = None;
        for on in [true, false] {
            Snapshot::parse(&c.feed(0, 1, Some(on))).unwrap();
            revision = live.update(&c, &mut m, revision, 2).unwrap();
            assert_eq!(
                Snapshot::parse(&c.bus_snapshot(1, true))
                    .unwrap()
                    .removal_guard,
                on.then_some(RemovalGuard::Send)
            );
            assert_eq!(c.resize(Some(1)), "routing transition");
            m.enqueue(0, None, 2, 2).unwrap();
            m.render(&mut [0.; 4]).unwrap();
            revision = live.update(&c, &mut m, revision, 2).unwrap();
            if on {
                assert_eq!(c.resize(Some(1)), "invalid request");
            }
        }
        assert_eq!(Snapshot::parse(&c.resize(Some(1))).unwrap().buses, 1);
        assert_eq!(live.update(&c, &mut m, revision, 2).unwrap(), Some(3));
        assert_eq!(m.bus_peaks().len(), 1);
    }

    #[test]
    fn reverse_order_chain_rewires_1000_times_without_replaying_an_input() {
        let c = Control::with_buses(&[1000], 128).unwrap();
        let mut m = crate::mix::Mixer::with_buses(&[384], 128).unwrap();
        assert!(c.edit_bus(0, 0, Edit::Mute(true)));
        assert!(c.edit_bus(127, 0, Edit::Mute(false)));
        let attach = |dst, src, on| {
            Snapshot::parse(&c.feed(dst, src, Some(on)))
                .unwrap()
                .revision
        };
        let input = [0.25, -0.5];
        // Keep Main silent while preparing the reverse-index chain from 127 down to 1.
        for src in (2..=127).rev() {
            let rev = attach(src - 1, src, true);
            assert_eq!(adopt(&c, &mut m, 1), rev as u64);
            m.enqueue(0, Some(&input), 2, 1).unwrap();
            let mut sample = [0.; 2];
            m.render_bus(&mut sample, src as usize - 1).unwrap();
            assert_eq!(sample, input);
            c.patch.apply(&mut m.routing, rev as u64, 1);
        }
        let duration = 240;
        let mut block = [0.; 480];
        for frame in block.as_chunks_mut::<2>().0 {
            *frame = input;
        }
        let mut out = [0.; 480];
        let mut last = [0.; 2];
        for edit in 0..1000 {
            let on = edit % 2 == 0;
            let rev = attach(0, 1, on);
            assert_eq!(rev, edit + 129);
            assert_eq!(adopt(&c, &mut m, duration), rev as u64);
            m.enqueue(0, Some(&block), 2, duration).unwrap();
            m.render(&mut out).unwrap();
            for &frame in out.as_chunks::<2>().0 {
                for (v, old) in frame.into_iter().zip(last) {
                    assert!((v - old).abs() <= 0.5 / 240. + 1e-6);
                }
                last = frame;
            }
            assert_eq!(last, if on { input } else { [0.; 2] });
            assert_eq!(m.ready_frames(), 0);
            c.patch.apply(&mut m.routing, rev as u64, duration);
        }
        assert_eq!(
            (m.stats.missed, m.stats.discarded, m.stats.clipped),
            (0, 0, 0)
        );
    }

    #[test]
    fn feed_wire_is_scoped_rejects_bad_graphs_and_preserves_revision() {
        let c = Control::with_buses(&[1000], 3).unwrap();
        let mut mixer = crate::mix::Mixer::with_buses(&[8], 3).unwrap();
        let inspect = |src, dst, on| Snapshot::parse(&c.feed(dst, src, on)).unwrap();
        for state in [None, Some(true), Some(false)] {
            let req = Request::Feed(2, 1, state);
            assert_eq!(Request::decode(&req.encode()), Some(req));
        }
        let initial = c.feed(2, 1, None);
        assert_eq!(inspect(1, 2, None).feed, Some((1, false)));
        for bad in ["3:0", "1:2", "2:1", "1:0 feed=1:0", "-1:1"] {
            assert!(Snapshot::parse(&initial.replace("feed=1:0", &format!("feed={bad}"))).is_err());
        }
        assert_eq!(c.feed(u32::MAX, 1, Some(true)), "invalid request");
        assert_eq!(c.feed(0, 0, Some(true)), "routing cycle");
        assert_eq!(inspect(2, 1, Some(true)).revision, 1);
        assert_eq!(inspect(2, 1, Some(true)).revision, 1);
        assert_eq!(c.feed(0, 1, Some(true)), "routing transition");
        c.patch.apply(&mut mixer.routing, 0, 1);
        assert!(mixer.routing.order.is_empty());
        for i in 1..=2 {
            if i == 2 {
                assert_eq!(inspect(1, 0, Some(true)).revision, 2);
            }
            assert_eq!(adopt(&c, &mut mixer, 1), i);
            mixer.enqueue(0, None, 2, 1).unwrap();
            mixer.render(&mut [0.; 2]).unwrap();
            c.patch.apply(&mut mixer.routing, i, 1);
        }
        // Refuse both a direct reversal and a cycle closed through a third bus.
        assert_eq!(c.feed(2, 1, Some(true)), "routing cycle");
        assert_eq!(c.feed(2, 0, Some(true)), "routing cycle");
        assert_eq!(inspect(0, 2, None).revision, 2);
        assert_eq!(inspect(1, 0, None).feed, Some((1, true)));
        assert_eq!(inspect(2, 1, None).feed, Some((2, true)));
        assert_eq!(inspect(2, 1, Some(false)).revision, 3);
        let mut reopened = crate::mix::Mixer::with_buses(&[4], 3).unwrap();
        c.patch.restore(3, &mut reopened.routing).unwrap();
        adopt(&c, &mut reopened, 4);
        assert!(reopened.routing.incoming(0));
        assert!(!reopened.routing.incoming(1));
        assert_eq!(inspect(0, 2, Some(true)).revision, 4);
    }

    #[test]
    fn stereo_chain_sums_post_master_before_clipping_and_fades_across_packets() {
        let c = Control::with_buses(&[1000], 3).unwrap();
        let mut m = crate::mix::Mixer::with_buses(&[512], 3).unwrap();
        let feed = |m: &mut crate::mix::Mixer, n: usize| {
            let mut audio = [0.; 512];
            for frame in audio[..n * 2].as_chunks_mut::<2>().0 {
                frame.copy_from_slice(&[0.5, -0.25]);
            }
            m.enqueue(0, Some(&audio[..n * 2]), 2, n).unwrap();
        };
        let _ = c.feed(1, 2, Some(true));
        assert!(c.edit_bus(2, 0, Edit::Mute(false)));
        assert!(c.edit_master(2, Edit::Fader(500)));
        let v = adopt(&c, &mut m, 4);
        feed(&mut m, 1);
        let mut first = [0.; 2];
        m.render_bus(&mut first, 1).unwrap();
        assert_eq!(first, [0.0625, -0.03125]);
        feed(&mut m, 3);
        let mut tail = [0.; 6];
        m.render_bus(&mut tail, 1).unwrap();
        assert_eq!(tail, [0.125, -0.0625, 0.1875, -0.09375, 0.25, -0.125]);
        c.patch.apply(&mut m.routing, v, 4);
        let _ = c.feed(0, 1, Some(true));
        let v = adopt(&c, &mut m, 1);
        feed(&mut m, 129);
        let mut out = [0.; 129 * 6];
        m.render_all(&mut out).unwrap();
        for &frame in out.as_chunks::<6>().0 {
            assert_eq!(frame, [0.75, -0.375, 0.25, -0.125, 0.25, -0.125]);
        }
        assert_eq!(m.bus_peaks(), [0.75, 0.25, 0.25]);
        assert_eq!(m.ready_frames(), 0);
        c.patch.apply(&mut m.routing, v, 4);
        let _ = c.feed(1, 2, Some(false));
        let v = adopt(&c, &mut m, 4);
        assert_eq!(c.feed(2, 0, Some(true)), "routing transition");
        feed(&mut m, 5);
        let mut off = [0.; 10];
        m.render(&mut off).unwrap();
        assert_eq!(
            off,
            [
                0.6875, -0.34375, 0.625, -0.3125, 0.5625, -0.28125, 0.5, -0.25, 0.5, -0.25
            ]
        );
        c.patch.apply(&mut m.routing, v, 4);
        assert!(!m.routing.incoming(1));
        let _ = c.feed(2, 0, Some(true));
        adopt(&c, &mut m, 1);
        feed(&mut m, 1);
        m.render_bus(&mut first, 2).unwrap();
        assert_eq!(first, [0.5, -0.25]);
    }

    #[test]
    fn master_state_is_local_to_the_bus_and_shares_the_strip_revision() {
        let c = Control::with_buses(&[800], 2).unwrap();
        let read = |bus| Snapshot::parse(&c.bus_snapshot(bus, true)).unwrap();
        assert_eq!(read(1).master.word(), 1000);
        assert!(!c.edit_master(2, Edit::Mute(true)));
        assert!(!c.edit_master(0, Edit::Solo(true)));
        assert!(!c.edit_master(0, Edit::Fader(1001)));
        assert_eq!(read(0).revision, 0);
        for edit in [Edit::Mute(true), Edit::Fader(425)] {
            let request = Request::Master(1, edit);
            assert_eq!(Request::decode(&request.encode()), Some(request));
            assert!(c.edit_master(1, edit));
        }
        assert_eq!(read(1).master.word(), 1024 + 425);
        assert_eq!(read(0).master.word(), 1000);
        let mut levels = [0; 4];
        assert_eq!(c.pending_levels(None, &mut levels), Some(2));
        assert_eq!(levels, [800, 1024 + 800, 1000, 1024 + 425]);
        let row = c.bus_snapshot(1, true);
        assert!(row.contains(" master=1449 "));
        for malformed in ["1001", "2048", "0 master=0", "-1"] {
            assert!(
                Snapshot::parse(&row.replace("master=1449", &format!("master={malformed}")))
                    .is_err()
            );
        }
        assert!(c.edit_master(1, Edit::Mute(false)));
        assert_eq!(read(1).master.word(), 425);
        for edit in [Edit::Fader(1001), Edit::Solo(true)] {
            assert!(Request::decode(&Request::Master(1, edit).encode()).is_none());
        }
    }

    #[test]
    fn clock_query_is_read_only_and_rejects_payloads() {
        let op = Request::Clock(1);
        let mut bytes = op.encode();
        assert_eq!(Request::decode(&bytes), Some(op));
        bytes[12] = 1;
        assert_eq!(Request::decode(&bytes), None);
        let engine = Control::with_buses(&[500, 750], 3).unwrap();
        let before = engine.report();
        assert_eq!(engine.clocks.len(), 2);
        assert!(engine.input_clock(0).unwrap().contains("ppm=pending"));
        assert!(engine.input_clock(u32::MAX).is_none());
        assert_eq!(before, engine.report());
    }

    #[test]
    fn auxiliary_edits_and_reads_are_scoped_and_share_one_revision() {
        assert!(Control::with_buses(&[1000], 0).is_err());
        assert!(Control::with_buses(&[1, 1], usize::MAX).is_err());
        let c = Control::with_buses(&[600, 500], 3).unwrap();
        let read = |i| Snapshot::parse(&c.bus_snapshot(i, true)).unwrap();
        assert!(read(1).strips.iter().all(|s| s.muted()));
        assert!(!c.edit(2, Edit::Mute(false)));
        assert!(!c.edit_bus(3, 0, Edit::Mute(false)));
        assert!(!c.edit_bus(2, 2, Edit::Mute(false)));
        assert!(Snapshot::parse(&c.bus_snapshot(u32::MAX, true)).is_err());
        assert!(c.edit_bus(2, 1, Edit::Mute(false)));
        assert!(c.edit_bus(2, 1, Edit::Fader(725)));
        assert_eq!(read(0).gains, [600, 500]);
        assert_eq!(read(1).gains, [600, 500]);
        assert_eq!(read(2).gains, [600, 725]);
        assert_eq!((read(2).bus, read(2).buses), (2, 3));
        assert_eq!(read(0).revision, 2);
        let mut words = [0; 9];
        assert_eq!(c.pending_levels(None, &mut words), Some(2));
        assert_eq!(words[5], 725);
        let wire = c.bus_snapshot(2, true);
        for bad in ["bus=3 buses=3", "bus=0 buses=0", "bus=0 buses=2147483648"] {
            assert!(Snapshot::parse(&wire.replace("bus=2 buses=3", bad)).is_err());
        }
        for request in [
            Request::View(2),
            Request::Send(2, 63, Edit::Balance(-910)),
            Request::Send(1, 0, Edit::PreFader(3, true)),
        ] {
            assert_eq!(Request::decode(&request.encode()), Some(request));
        }
        for request in [
            Request::Send(0, 65536, Edit::Mute(true)),
            Request::Send(2, 0, Edit::Balance(-1001)),
        ] {
            assert!(Request::decode(&request.encode()).is_none());
        }
        let many = Control::with_buses(&[1000; 64], 129).unwrap();
        assert_eq!(
            Snapshot::parse(&many.bus_snapshot(128, true))
                .unwrap()
                .strips
                .len(),
            64
        );
    }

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
        let mut gains = [0; 3];
        assert_eq!(control.pending_levels(None, &mut gains), Some(0));
        assert_eq!(gains, [200, 400, 1000]);
        assert_eq!(control.pending_levels(Some(0), &mut gains), None);

        // Pause the writer between storing the first gain and committing it.
        control.sequence.store(1, SeqCst);
        control.board.lock().unwrap().levels[0].store(800, SeqCst);
        assert_eq!(control.pending_levels(Some(0), &mut gains), None);
        assert_eq!(gains, [200, 400, 1000]);
        control.sequence.store(2, SeqCst);
        assert!(control.apply(1, 0));
        assert_eq!(control.pending_levels(Some(0), &mut gains), Some(2));
        assert_eq!(gains, [800, 0, 1000]);
        assert_eq!(Snapshot::parse(&control.report()).unwrap().revision, 2);

        // Reopening a stream needs the last complete set even if no command changed.
        gains.fill(0);
        assert_eq!(control.pending_levels(None, &mut gains), Some(2));
        assert_eq!(gains, [800, 0, 1000]);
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
            let mut gains = [0; 3];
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
            assert_eq!(gains, [50_000 % 1001, 50_000 % 1001, 1000]);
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
        assert_eq!(control.board.lock().unwrap().levels[1].load(Relaxed), 0);
    }
}
