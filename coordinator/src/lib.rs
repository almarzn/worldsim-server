//! Moves ground from the zones that have too much to do to the others, while the game runs. It holds nothing that
//! another coordinator cannot find again: the map is in the store, and every zone tells its load each second.

use std::{collections::BTreeMap, time::Duration};

use worldsim_bus::{Passing, ZoneBus, ZoneNews};
use worldsim_core::ZoneId;
use worldsim_snapshots::{Answer, Drawn, Lease, Question, Store};
use worldsim_zone_messages::{Load, WorldMap};

mod plan;

pub use plan::{Limits, cost_of};

/// In the store, the coordinator that leads has the lease of a zone that no map has.
pub const LEAD: ZoneId = ZoneId(u32::MAX);
/// A zone tells its load each second. One that is silent for this long has no server.
const SILENT: Duration = Duration::from_secs(3);
/// After a map counts, those on ground given away leave in small groups. The loads say little until then.
const SETTLES: Duration = Duration::from_secs(10);
/// The load has to stay uneven for this long.
const LASTS: Duration = Duration::from_secs(5);
const PLAN_EVERY: Duration = Duration::from_secs(1);

/// What a step did, for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    Leads,
    Follows,
    /// The store took a new map.
    Drew,
}

pub struct Coordinator<B, S> {
    bus: B,
    store: S,
    limits: Limits,
    lease: Lease,
    leads: bool,
    /// What the zones said last, and when.
    loads: BTreeMap<ZoneId, (Duration, Load)>,
    /// The last map, and the clock of the store when it was read, which was that at least.
    last: Option<(Drawn, Duration)>,
    uneven: Option<Duration>,
    planned: Duration,
    /// Until the store answers.
    drawing: bool,
}

impl<B: ZoneBus, S: Store> Coordinator<B, S> {
    pub fn new(bus: B, store: S, limits: Limits) -> Self {
        Self {
            bus,
            store,
            limits,
            lease: Lease::new(vec![LEAD]),
            leads: false,
            loads: BTreeMap::new(),
            last: None,
            uneven: None,
            planned: Duration::ZERO,
            drawing: false,
        }
    }

    /// `now` is the time since any fixed instant, on a clock that never goes back.
    pub fn step(&mut self, now: Duration) -> Option<News> {
        self.hear_zones(now);
        let drew = self.hear_store(now);
        if let Some(question) = self.lease.question(now) {
            self.store.ask(question);
        }
        let leads = self.lease.zone(now).is_some();
        if leads != self.leads {
            self.leads = leads;
            if !leads {
                // Its lease is over. It waits for the next one like the others.
                self.lease = Lease::new(vec![LEAD]);
            }
            return Some(if leads { News::Leads } else { News::Follows });
        }
        if leads && !self.drawing && now.saturating_sub(self.planned) >= PLAN_EVERY {
            self.planned = now;
            self.plan(now);
        }
        drew.then_some(News::Drew)
    }

    /// The load of each zone with a server.
    pub fn loads(&self, now: Duration) -> BTreeMap<ZoneId, Load> {
        self.loads
            .iter()
            .filter(|(_, (at, _))| now.saturating_sub(*at) < SILENT)
            .map(|(&zone, (_, load))| (zone, load.clone()))
            .collect()
    }

    fn hear_zones(&mut self, now: Duration) {
        while let Some(news) = self.bus.receive() {
            if let ZoneNews::Passing(Passing::Load { zone, payload }) = news
                && let Some(load) = Load::decode(&payload)
            {
                self.loads.insert(zone, (now, load));
            }
        }
    }

    /// Whether the store took a map.
    fn hear_store(&mut self, now: Duration) -> bool {
        let mut drew = false;
        while let Some(answer) = self.store.answer() {
            let time = self.lease.hear(now, &answer);
            match answer {
                Answer::Held {
                    drawn: Some(drawn), ..
                } => {
                    if let Some((at, wrong)) = time {
                        self.last = Some((drawn, at.saturating_sub(wrong)));
                    }
                }
                Answer::Drawn { done } => {
                    self.drawing = false;
                    // What it knew of the map is from before.
                    self.last = None;
                    drew |= done;
                }
                Answer::Held { drawn: None, .. }
                | Answer::NotHeld { .. }
                | Answer::Taken { .. }
                | Answer::Refused { .. }
                | Answer::Saved { .. }
                | Answer::Loaded { .. }
                | Answer::NotLoaded { .. }
                | Answer::Found { .. }
                | Answer::AllLoaded => {}
            }
        }
        drew
    }

    fn plan(&mut self, now: Duration) {
        let loads = self.loads(now);
        let Some((drawn, time)) = &self.last else {
            return;
        };
        let settled = *time >= drawn.counts_from() + SETTLES;
        if !settled || !plan::is_uneven(&loads, self.limits) {
            self.uneven = None;
            return;
        }
        let since = *self.uneven.get_or_insert(now);
        if now.saturating_sub(since) < LASTS {
            return;
        }
        // The next try, if there is no better map now.
        self.uneven = None;
        let Some(map) = WorldMap::decode(&drawn.map) else {
            return;
        };
        let map = plan::plan(&map, &loads, self.limits);
        if let Some(map) = map {
            self.store.ask(Question::Draw {
                after: drawn.number,
                map: map.encode(),
                now: *time,
            });
            self.drawing = true;
        }
    }
}
