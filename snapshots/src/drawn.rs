//! The map of the world, which goes from one version to the next at the same tick on every server.

use std::{sync::Arc, time::Duration};

use crate::STOP_AFTER;

/// A map counts this long after the store took it: `Lead` of `proofs/layout-switch`. A server that still runs has read
/// the store less than [`STOP_AFTER`] ago, so it knows of every map that counts, even from a store that is late by the
/// rest.
pub const MAP_COUNTS_AFTER: Duration = Duration::from_secs(10);
const _: () = assert!(MAP_COUNTS_AFTER.as_millis() > 2 * STOP_AFTER.as_millis());

/// The last map that someone drew, as the store has it. The store does not read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drawn {
    /// A later map has a higher number. They do not follow each other.
    pub number: u64,
    /// When the store took it, on its clock.
    pub at: Duration,
    pub map: Arc<[u8]>,
    /// The one that counts until this one does.
    pub before: Arc<[u8]>,
}

impl Drawn {
    /// On the clock of the store.
    pub fn counts_from(&self) -> Duration {
        self.at + MAP_COUNTS_AFTER
    }

    /// `OneAtATime` of the model. A server knows only the last map and the one before, so nobody draws another one while
    /// the last does not count yet. `now` is a time that the clock of the store has reached.
    pub(crate) fn lets_draw(&self, after: u64, now: Duration) -> bool {
        self.number == after && now >= self.counts_from()
    }
}

/// How long the map before is, that map, then the new one.
pub(crate) fn encode(before: &[u8], map: &[u8]) -> Vec<u8> {
    let length = u32::try_from(before.len()).unwrap_or(u32::MAX);
    [&length.to_le_bytes(), before, map].concat()
}

/// `None` if it is no such thing.
pub(crate) fn decode(number: u64, at: Duration, bytes: &[u8]) -> Option<Drawn> {
    let (length, maps) = bytes.split_first_chunk()?;
    let length = usize::try_from(u32::from_le_bytes(*length)).ok()?;
    let (before, map) = maps.split_at_checked(length)?;
    Some(Drawn {
        number,
        at,
        map: map.into(),
        before: before.into(),
    })
}
