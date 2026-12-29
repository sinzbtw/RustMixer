//! Input strip and its stereo send. Control units stay integer until a revision changes.
const GAIN: u32 = 0x3ff;
const MUTE: u32 = 1 << 10;
const SOLO: u32 = 1 << 11;
const INVERT: u32 = 1 << 12;
const ROUTES: u32 = 0b1111 << 13;
const DIRECT: u32 = 0b1001;
const BALANCE: u32 = 0x7ff << 17;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Fader(u32),
    Mute(bool),
    Solo(bool),
    Invert(bool),
    Route(u32, bool),
    Balance(i32),
    PreFader(u32, bool),
}

impl Edit {
    /// Only absolute edits go over IPC. A retry cannot flip a switch twice.
    pub fn decode(kind: u32, n: u32) -> Option<Self> {
        match (kind, n) {
            (4, 0..=1000) => Some(Self::Fader(n)),
            (5, 0..=1) => Some(Self::Mute(n != 0)),
            (6, 0..=1) => Some(Self::Solo(n != 0)),
            (7, 0..=1) => Some(Self::Invert(n != 0)),
            (8..=11, 0..=1) => Some(Self::Route(kind - 8, n != 0)),
            (12, 0..=2000) => Some(Self::Balance(n as i32 - 1000)),
            (13..=16, 0..=1) => Some(Self::PreFader(kind - 13, n != 0)),
            _ => None,
        }
    }

    pub(crate) fn words(self) -> (u32, u32) {
        match self {
            Self::Fader(n) => (4, n),
            Self::Mute(b) => (5, b.into()),
            Self::Solo(b) => (6, b.into()),
            Self::Invert(b) => (7, b.into()),
            Self::Route(i @ 0..=3, b) => (8 + i, b.into()),
            Self::Balance(n @ -1000..=1000) => (12, (n + 1000) as u32),
            Self::PreFader(i @ 0..=3, b) => (13 + i, b.into()),
            _ => (u32::MAX, 0),
        }
    }
}

/// A plain permille gain is straight stereo. Bits 0..9 contain gain, then
/// mute, solo and polarity. Bits 13..16 toggle the four default sends.
/// Bits 17..27 hold signed balance in two's complement. Bits 28..31 select pre-fader taps.
#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
pub struct Strip(u32);

impl Strip {
    pub fn new(gain: u32) -> Option<Self> {
        (gain <= 1000).then_some(Self(gain))
    }

    /// A stereo output accepts only a saved level and mute flag.
    pub fn from_master(word: u32) -> Option<Self> {
        if word & !(GAIN | MUTE) != 0 {
            return None;
        }
        Self::from_word(word)
    }

    pub fn from_word(word: u32) -> Option<Self> {
        let s = Self(word);
        (s.gain() <= 1000 && s.balance().abs() <= 1000).then_some(s)
    }

    pub fn word(self) -> u32 {
        self.0
    }
    pub fn gain(self) -> u32 {
        self.0 & GAIN
    }
    pub fn muted(self) -> bool {
        self.0 & MUTE != 0
    }
    pub fn solo(self) -> bool {
        self.0 & SOLO != 0
    }
    pub fn inverted(self) -> bool {
        self.0 & INVERT != 0
    }
    pub fn balance(self) -> i32 {
        ((self.0 << 4) as i32) >> 21
    }
    pub fn routes(self) -> u32 {
        ((self.0 & ROUTES) >> 13) ^ DIRECT
    }

    pub fn pre_fader(self) -> u32 {
        self.0 >> 28
    }

    pub fn edit(self, command: Edit) -> Option<Self> {
        let (mask, replacement) = match command {
            Edit::Fader(n @ 0..=1000) => (GAIN, n),
            Edit::Mute(on) => (MUTE, if on { MUTE } else { 0 }),
            Edit::Solo(on) => (SOLO, if on { SOLO } else { 0 }),
            Edit::Invert(on) => (INVERT, if on { INVERT } else { 0 }),
            Edit::Balance(n @ -1000..=1000) => (BALANCE, ((n as u32) & 0x7ff) << 17),
            Edit::PreFader(cell @ 0..=3, on) => {
                let bit = 1 << (28 + cell);
                (bit, if on { bit } else { 0 })
            }
            Edit::Route(cell @ 0..=3, on) => {
                let bit = 1 << cell;
                let sends = if on {
                    self.routes() | bit
                } else {
                    self.routes() & !bit
                };
                (ROUTES, (sends ^ DIRECT) << 13)
            }
            _ => return None,
        };
        Some(Self((self.0 & !mask) | replacement))
    }

    /// Row-major outputs. Each row contains its sends from L then R.
    pub fn coefficients(self, any_solo: bool) -> [f32; 4] {
        if self.muted() || (any_solo && !self.solo()) {
            return [0.; 4];
        }
        let fader = self.gain() as f32 / 1000.;
        let polarity = if self.inverted() { -1. } else { 1. };
        let balance = self.balance() as f32 / 1000.;
        let left = polarity * (1. - balance.max(0.));
        let right = polarity * (1. + balance.min(0.));
        let mask = self.routes();
        let mut result = [0.; 4];
        for (n, v) in result.iter_mut().enumerate() {
            if mask & (1 << n) != 0 {
                let level = if self.pre_fader() & (1 << n) != 0 {
                    1.
                } else {
                    fader
                };
                *v = level * if n % 2 == 0 { left } else { right };
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_balance_codes_round_trip_without_changing_other_fields() {
        let first = Strip::new(875)
            .unwrap()
            .edit(Edit::Mute(true))
            .unwrap()
            .edit(Edit::Route(1, true))
            .unwrap()
            .edit(Edit::Solo(true))
            .unwrap();
        for n in -1000..=1000 {
            let edit = Edit::Balance(n);
            let (kind, value) = edit.words();
            assert_eq!(Edit::decode(kind, value), Some(edit));
            let candidate = first.edit(edit).unwrap();
            assert_eq!(candidate.balance(), n);
            assert_eq!(candidate.word() & !BALANCE, first.word() & !BALANCE);
            assert_eq!(Strip::from_word(candidate.word()), Some(candidate));
        }
        assert!(Strip::new(1001).is_none());
        for mask in 0..16 {
            let mut strip = first;
            for cell in 0..4 {
                let edit = Edit::PreFader(cell, mask & (1 << cell) != 0);
                let (kind, n) = edit.words();
                assert_eq!(Edit::decode(kind, n), Some(edit));
                strip = strip.edit(edit).unwrap();
            }
            assert_eq!(strip.pre_fader(), mask);
            assert_eq!(strip.word() & 0x0fff_ffff, first.word());
            assert_eq!(Strip::from_word(strip.word()), Some(strip));
        }
        assert!(Edit::decode(13, 2).is_none());
        assert!(Edit::decode(17, 0).is_none());
        assert!(Strip::from_word(1001 << 17).is_none());
        assert!(Strip::from_word(1024 << 17).is_none());
        assert!(Edit::decode(5, 2).is_none());
        assert!(Edit::decode(12, 2001).is_none());
    }
}
