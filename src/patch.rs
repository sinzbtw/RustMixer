//! Stereo sends between buses. Only the controller prepares and reclaims plans.
use crate::graph::{self, Invalid, SendLevel};
use crate::mix::{BLOCK, STEREO};
use std::sync::{
    Mutex,
    atomic::{
        AtomicPtr, AtomicU64,
        Ordering::{AcqRel, Acquire, Release, SeqCst},
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rejected {
    Unknown,
    Feedback,
    Busy,
}

#[derive(Default)]
pub(crate) struct Program {
    pub order: Vec<usize>,
    layout: Option<Box<crate::control::Resize>>,
    // Fan-out shares a single unclipped stereo block per active source bus.
    cache: Vec<[[f32; STEREO]; BLOCK]>,
    slots: Vec<Option<usize>>,
    inputs: Vec<Vec<Feed>>,
    change: Option<(usize, bool)>,
    remaining: usize,
    ramp: usize,
    revision: u64,
}

struct Feed {
    slot: usize,
    changing: bool,
}

impl Program {
    fn prepare(
        buses: usize,
        links: &[(usize, usize)],
        change: Option<(usize, usize, bool)>,
        revision: u64,
    ) -> Result<Self, Invalid> {
        let mut edges = Vec::with_capacity(links.len() + 1);
        for &(src, dst) in links {
            edges.push(SendLevel {
                from: src,
                to: dst,
                gain: 1.,
            });
        }
        // The retiring edge remains a dependency until the final fade sample.
        if let Some((src, dst, false)) = change {
            edges.push(SendLevel {
                from: src,
                to: dst,
                gain: 1.,
            });
        }
        let (order, sends) = graph::schedule(0, buses, &edges)?;
        let mut slots = vec![None; buses];
        let mut inputs: Vec<Vec<Feed>> = (0..buses).map(|_| Vec::new()).collect();
        let mut cache = Vec::new();
        for edge in sends {
            let slot = *slots[edge.from].get_or_insert_with(|| {
                cache.push([[0.; STEREO]; BLOCK]);
                cache.len() - 1
            });
            let changing = change.is_some_and(|(a, b, _)| (a, b) == (edge.from, edge.to));
            inputs[edge.to].push(Feed { slot, changing });
        }
        Ok(Self {
            order,
            cache,
            slots,
            inputs,
            change: change.map(|(_, dst, on)| (dst, on)),
            revision,
            ..Default::default()
        })
    }

    pub fn incoming(&self, bus: usize) -> bool {
        !self.inputs.is_empty() && !self.inputs[bus].is_empty()
    }

    #[inline]
    pub fn sum(&self, bus: usize, frame: usize) -> [f32; STEREO] {
        let mut pair = [0.; STEREO];
        for feed in &self.inputs[bus] {
            let gain = if feed.changing {
                let old = self.remaining.saturating_sub(frame + 1) as f32 / self.ramp as f32;
                if self.change.unwrap().1 {
                    1. - old
                } else {
                    old
                }
            } else {
                1.
            };
            for (out, v) in pair.iter_mut().zip(self.cache[feed.slot][frame]) {
                *out += v * gain;
            }
        }
        pair
    }

    pub fn output(&mut self, bus: usize) -> Option<&mut [[f32; STEREO]; BLOCK]> {
        let slot = (*self.slots.get(bus)?)?;
        Some(&mut self.cache[slot])
    }

    pub fn advance(&mut self, n: usize) {
        if self.remaining == 0 {
            return;
        }
        self.remaining = self.remaining.saturating_sub(n);
        if self.remaining == 0 {
            let (dst, connected) = self.change.take().unwrap();
            let row = &mut self.inputs[dst];
            if connected {
                for feed in row {
                    feed.changing = false;
                }
            } else {
                // Feed is plain data. Compact in place and keep the reserved capacity.
                row.retain(|feed| !feed.changing);
            }
        }
    }
}

#[derive(Default)]
struct Book {
    links: Vec<(usize, usize)>,
    revision: u64,
}

/// One IPC writer and one service loop. A fade completes before the next
/// topology edit so reversing a removed edge can never close a transient cycle.
#[derive(Default)]
pub(crate) struct Patchbay {
    book: Mutex<Book>,
    slot: AtomicPtr<Program>,
    offered: AtomicU64,
    settled: AtomicU64,
}

impl Patchbay {
    /// Inspect accepted slot pairs on the controller without cloning the full graph.
    pub(crate) fn with_links<T>(&self, inspect: impl FnOnce(&[(usize, usize)]) -> T) -> T {
        inspect(&self.book.lock().unwrap().links)
    }

    pub fn connected(&self, src: usize, dst: usize) -> bool {
        self.book.lock().unwrap().links.contains(&(src, dst))
    }

    /// Controller only. A retiring edge still carries audio until its ramp settles.
    pub fn references(&self, bus: usize) -> bool {
        self.book
            .lock()
            .unwrap()
            .links
            .iter()
            .any(|&(a, b)| a == bus || b == bus)
    }

    /// Called only by the serialized IPC writer sharing the strip revision.
    pub fn edit(
        &self,
        buses: usize,
        src: usize,
        dst: usize,
        on: bool,
        seq: &AtomicU64,
    ) -> Result<(), Rejected> {
        if src >= buses || dst >= buses {
            return Err(Rejected::Unknown);
        }
        if src == dst {
            return Err(Rejected::Feedback);
        }
        let mut book = self.book.lock().unwrap();
        let pair = (src, dst);
        if book.links.contains(&pair) == on {
            return Ok(());
        }
        if book.revision != self.settled.load(Acquire) {
            return Err(Rejected::Busy);
        }
        let mut links = book.links.clone();
        if on {
            links.push(pair);
        } else {
            links.retain(|&p| p != pair);
        }
        let rev = seq.load(SeqCst) / 2 + 1;
        let program = Program::prepare(buses, &links, Some((src, dst, on)), rev)
            .map_err(|_| Rejected::Feedback)?;
        self.offer(program, links, &mut book, seq);
        Ok(())
    }

    pub fn resize(
        &self,
        change: crate::control::Resize,
        remove: Option<usize>,
        seq: &AtomicU64,
    ) -> Result<(), Rejected> {
        let mut book = self.book.lock().unwrap();
        if book.revision != self.settled.load(Acquire) {
            return Err(Rejected::Busy);
        }
        let mut links = book.links.clone();
        if let Some(slot) = remove {
            for (a, b) in &mut links {
                if *a == slot || *b == slot {
                    return Err(Rejected::Unknown);
                }
                *a -= usize::from(*a > slot);
                *b -= usize::from(*b > slot);
            }
        }
        let rev = seq.load(SeqCst) / 2 + 1;
        let mut program =
            Program::prepare(change.buses(), &links, None, rev).map_err(|_| Rejected::Unknown)?;
        program.layout = Some(Box::new(change));
        self.offer(program, links, &mut book, seq);
        Ok(())
    }

    fn offer(
        &self,
        program: Program,
        links: Vec<(usize, usize)>,
        book: &mut Book,
        seq: &AtomicU64,
    ) {
        let rev = program.revision;
        let next = Box::into_raw(Box::new(program));
        seq.fetch_add(1, SeqCst);
        let old = self.slot.swap(next, AcqRel);
        book.links = links;
        book.revision = rev;
        self.offered.store(rev, Release);
        seq.fetch_add(1, SeqCst);
        Self::reclaim(old);
    }

    /// Before stream start only. A reopened group needs the latest accepted edges.
    pub fn restore(&self, buses: usize, live: &mut Program) -> Result<(), Invalid> {
        let book = self.book.lock().unwrap();
        if book.revision != 0 {
            *live = Program::prepare(buses, &book.links, None, book.revision)?;
            self.settled.store(book.revision, Release);
        }
        Ok(())
    }

    /// Move prepared vectors at the block boundary. A later edit on the
    /// controller frees the previous storage. Never wait for the writer.
    #[inline]
    pub fn apply<'a>(
        &self,
        live: &'a mut Program,
        version: u64,
        ramp: usize,
    ) -> Option<(u64, &'a mut crate::control::Resize)> {
        let ticket = self.offered.load(Acquire);
        if ticket > live.revision && ticket <= version {
            let ptr = self.slot.swap(std::ptr::null_mut(), AcqRel);
            if ptr.is_null() {
                return None;
            }
            // SAFETY: swap transferred exclusive ownership of a staged Box.
            // No other party has a reference to it before we return the slot.
            unsafe {
                std::ptr::swap(ptr, live);
            }
            self.slot.store(ptr, Release);
            if let Some(layout) = live.layout.as_deref_mut() {
                return Some((ticket, layout));
            }
            live.ramp = ramp.max(1);
            live.remaining = live.ramp;
        }
        if live.remaining == 0 && live.revision != 0 && self.settled.load(Acquire) != live.revision
        {
            self.settled.store(live.revision, Release);
        }
        None
    }

    fn reclaim(ptr: *mut Program) {
        if !ptr.is_null() {
            // SAFETY: only the controller frees a removed, exclusively owned Box.
            // The service returns the slot before acknowledging its revision.
            drop(unsafe { Box::from_raw(ptr) });
        }
    }
}

impl Drop for Patchbay {
    fn drop(&mut self) {
        Self::reclaim(*self.slot.get_mut());
    }
}
