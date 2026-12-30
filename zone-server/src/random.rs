//! Random numbers that are the same at every run (rule 23).

/// `SplitMix64`.
pub(crate) struct Random(u64);

impl Random {
    /// The numbers of one `user` of one `purpose`.
    pub(crate) fn new(purpose: u64, user: u64) -> Self {
        Self(Self(purpose ^ user).next())
    }

    /// To go on elsewhere with [`Self::from_state`].
    pub(crate) fn state(&self) -> u64 {
        self.0
    }

    pub(crate) fn from_state(state: u64) -> Self {
        Self(state)
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// From 0 to 1, 1 excluded.
    pub(crate) fn share(&mut self) -> f32 {
        let [a, b, ..] = self.next().to_be_bytes();
        f32::from(u16::from_be_bytes([a, b])) / 65_536.0
    }

    /// A whole number under `count`, or `None` if there is none.
    pub(crate) fn below(&mut self, count: usize) -> Option<usize> {
        usize::try_from(self.next().checked_rem(count as u64)?).ok()
    }

    pub(crate) fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.share()
    }
}
