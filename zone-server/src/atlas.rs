use std::sync::Arc;

use worldsim_core::{TICKS_PER_SECOND, Tick};
use worldsim_snapshots::Drawn;

/// Which map of the world counts: `proofs/layout-switch` on the side of the servers. Every server that runs changes map
/// at the same tick, because it hears of each map in every [`worldsim_snapshots::Answer::Held`], long before the map
/// counts, and stops when it hears nothing.
pub struct Atlas {
    last: Drawn,
    /// Whether the last map counts already.
    turned: bool,
}

impl Atlas {
    /// Gives the map that counts at the tick `now` too.
    pub fn new(last: Drawn, now: Tick) -> (Self, Arc<[u8]>) {
        let turned = now >= counts_from(&last);
        let map = if turned { &last.map } else { &last.before };
        let map = map.clone();
        (Self { last, turned }, map)
    }

    /// Takes what the store says is the last map. `true` if it is a new one.
    pub fn hear(&mut self, drawn: &Drawn) -> bool {
        let new = drawn.number > self.last.number;
        if new {
            self.last = drawn.clone();
            self.turned = false;
        }
        new
    }

    /// The map that does not count yet, if there is one. A server that has just taken a zone can start with one.
    pub fn next(&self) -> Option<&Arc<[u8]>> {
        (!self.turned && self.last.map != self.last.before).then_some(&self.last.map)
    }

    /// Before the tick `next`: the map that counts from now on, if it is another one. Each one is given once.
    pub fn turn(&mut self, next: Tick) -> Option<Arc<[u8]>> {
        if self.turned || next < counts_from(&self.last) {
            return None;
        }
        let map = self.next().cloned();
        self.turned = true;
        map
    }
}

/// The first tick with the map. Ticks go by the clock of the store, so it has the same number in every zone.
fn counts_from(drawn: &Drawn) -> Tick {
    let period = u128::from(1000 / TICKS_PER_SECOND) * 1_000_000;
    let tick = drawn.counts_from().as_nanos().div_ceil(period);
    Tick(u64::try_from(tick).unwrap_or(u64::MAX))
}
