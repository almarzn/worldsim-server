//! The lanes that this zone shares with others: what each side shows the other of the rides there.
//!
//! It is `proofs/lane` in code, and [`crate::passers`] carries the rides. A ride that left stays in the way of those
//! behind it until its new zone shows it, and a new server lets no ride leave before the other side says that it hears it.

use std::collections::{BTreeMap, BTreeSet};

use prost::Message;
use worldsim_bus::{Edge, Passing, ZoneBus};
use worldsim_core::{EntityId, OnLane, Tick, ZoneId};

use crate::{Kernel, traveller::proto};

/// Of whichever server of a zone, from its start on. A later one is always higher.
type Moment = (u32, Tick);

pub(crate) struct SharedLanes {
    zone: ZoneId,
    /// The number of this server.
    pub(crate) server: u32,
    /// The newest one of each zone. It counts until the next, however long that takes: `KeepLast` of the model.
    pictures: BTreeMap<ZoneId, Picture>,
    /// The zones that said once that they heard this server. No later server of them takes a ride from the servers before
    /// this one.
    open: BTreeSet<ZoneId>,
    /// `waits` of the model.
    gone: Vec<Gone>,
}

struct Picture {
    at: Moment,
    /// The newest picture that this zone had from the other one.
    heard: Option<Moment>,
    rides: Vec<OnLane>,
}

struct Gone {
    ride: EntityId,
    to: ZoneId,
    at: OnLane,
    /// The first tick after the other zone said that it has the ride.
    taken: Option<Tick>,
}

/// Whether to take a ride from a server.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Takes {
    Now,
    /// This server has not heard that one yet.
    Later,
    /// It is dead, and rides of the next one may be where this ride would be.
    Never,
}

impl SharedLanes {
    pub(crate) fn new(zone: ZoneId) -> Self {
        Self {
            zone,
            server: 0,
            pictures: BTreeMap::new(),
            open: BTreeSet::new(),
            gone: Vec::new(),
        }
    }

    pub(crate) fn takes(&self, from: ZoneId, server: u32) -> Takes {
        let last = self.pictures.get(&from).map(|picture| picture.at.0);
        if last.is_some_and(|last| last > server) {
            Takes::Never
        } else if last == Some(server) && self.is_heard_by(from) {
            Takes::Now
        } else {
            Takes::Later
        }
    }

    /// Whether the newest picture of a zone says that it heard this server. Then the server that made it was there after this
    /// one started. Without that, it may have died before.
    fn is_heard_by(&self, zone: ZoneId) -> bool {
        let heard = self.pictures.get(&zone).and_then(|picture| picture.heard);
        heard.is_some_and(|(server, _)| server == self.server)
    }

    pub(crate) fn leaves(&mut self, ride: EntityId, to: ZoneId, at: OnLane) {
        self.gone.push(Gone {
            ride,
            to,
            at,
            taken: None,
        });
    }

    /// Pictures come late, or twice. Only a newer one counts.
    pub(crate) fn see(&mut self, edge: &Edge) {
        let Some(picture) = Picture::decode(&edge.payload) else {
            return;
        };
        let last = self.pictures.get(&edge.from);
        if last.is_some_and(|last| last.at >= picture.at) {
            return;
        }
        self.gone.retain(|gone| {
            let shown = gone.to == edge.from
                && gone.taken.is_some_and(|taken| {
                    // It heard this zone after it took the ride.
                    let heard = picture.heard;
                    heard.is_some_and(|heard| heard >= (self.server, taken))
                });
            !shown
        });
        self.pictures.insert(edge.from, picture);
        if self.is_heard_by(edge.from) {
            self.open.insert(edge.from);
        }
    }

    /// Before the tick `next`, once the news are in: tells the traffic. `on_its_way` says whether no zone has said yet
    /// that it took a ride.
    pub(crate) fn before(
        &mut self,
        kernel: &mut impl Kernel,
        next: Tick,
        on_its_way: impl Fn(EntityId) -> bool,
    ) {
        for gone in &mut self.gone {
            if gone.taken.is_none() && !on_its_way(gone.ride) {
                gone.taken = Some(next);
            }
        }
        for zone in kernel.lane_zones() {
            let picture = self.pictures.get(&zone);
            let shown = picture.into_iter().flat_map(|picture| &picture.rides);
            let gone = self.gone.iter().filter(|gone| gone.to == zone);
            let rides = shown.chain(gone.map(|gone| &gone.at)).copied().collect();
            kernel.see_lanes(zone, self.open.contains(&zone), rides);
        }
    }

    /// After the tick. All rides that came must be in the world.
    pub(crate) fn show(&self, bus: &mut impl ZoneBus, kernel: &impl Kernel) {
        for to in kernel.lane_zones() {
            let picture = Picture {
                at: (self.server, kernel.tick()),
                heard: self.pictures.get(&to).map(|picture| picture.at),
                rides: kernel.show_lanes(to),
            };
            let edge = Edge {
                from: self.zone,
                to,
                payload: picture.encode(),
            };
            // One too large would hold thousands of rides. It is as if it was lost, and the rides wait.
            bus.send(Passing::Lanes(edge)).ok();
        }
    }
}

impl Picture {
    fn encode(&self) -> Vec<u8> {
        let moment = |(server, tick): Moment| proto::Moment {
            server,
            tick: tick.0,
        };
        let ride = |ride: &OnLane| proto::OnLane {
            lane: ride.lane,
            rear: ride.rear,
            front: ride.front,
            speed: ride.speed,
        };
        proto::Lanes {
            at: Some(moment(self.at)),
            heard: self.heard.map(moment),
            rides: self.rides.iter().map(ride).collect(),
        }
        .encode_to_vec()
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let from = proto::Lanes::decode(bytes).ok()?;
        let moment = |moment: proto::Moment| (moment.server, Tick(moment.tick));
        let ride = |ride: proto::OnLane| {
            let numbers = [ride.rear, ride.front, ride.speed];
            let ride = OnLane {
                lane: ride.lane,
                rear: ride.rear,
                front: ride.front,
                speed: ride.speed,
            };
            numbers.iter().all(|it| it.is_finite()).then_some(ride)
        };
        Some(Self {
            at: moment(from.at?),
            heard: from.heard.map(moment),
            rides: from.rides.into_iter().map(ride).collect::<Option<_>>()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: ZoneId = ZoneId(0);
    const NEXT: ZoneId = ZoneId(1);
    const RIDE: OnLane = OnLane {
        lane: 3,
        rear: 28.0,
        front: 32.0,
        speed: 5.0,
    };

    fn see(lanes: &mut SharedLanes, at: Moment, heard: Option<Moment>, rides: &[OnLane]) {
        let rides = rides.to_vec();
        let payload = Picture { at, heard, rides }.encode();
        lanes.see(&Edge {
            from: NEXT,
            to: HERE,
            payload,
        });
    }

    fn server(number: u32) -> SharedLanes {
        let mut lanes = SharedLanes::new(HERE);
        lanes.server = number;
        lanes
    }

    #[test]
    fn an_older_picture_changes_nothing() {
        let mut lanes = server(5);
        see(&mut lanes, (4, Tick(20)), None, &[RIDE]);
        see(&mut lanes, (4, Tick(19)), None, &[]);
        see(&mut lanes, (3, Tick(30)), None, &[]);
        assert_eq!(lanes.pictures[&NEXT].rides, [RIDE]);
        see(&mut lanes, (4, Tick(21)), None, &[]);
        assert_eq!(lanes.pictures[&NEXT].rides, []);
    }

    /// `broken-take-at-once` of the model, with a picture that a server made before it died.
    #[test]
    fn a_new_server_takes_a_ride_only_from_one_that_heard_it() {
        let mut lanes = server(5);
        assert!(lanes.takes(NEXT, 4) == Takes::Later);
        see(&mut lanes, (4, Tick(20)), Some((3, Tick(9))), &[]);
        assert!(lanes.takes(NEXT, 4) == Takes::Later);
        see(&mut lanes, (4, Tick(21)), Some((5, Tick(20))), &[]);
        assert!(lanes.takes(NEXT, 4) == Takes::Now);
    }

    /// `broken-unheard` of the model.
    #[test]
    fn a_ride_of_a_server_with_a_successor_is_never_taken() {
        let mut lanes = server(3);
        see(&mut lanes, (4, Tick(20)), Some((3, Tick(9))), &[]);
        assert!(lanes.takes(NEXT, 4) == Takes::Now);
        see(&mut lanes, (6, Tick(21)), None, &[]);
        assert!(lanes.takes(NEXT, 4) == Takes::Never);
        assert!(lanes.takes(NEXT, 6) == Takes::Later);
    }

    /// `broken-until-answer` of the model.
    #[test]
    fn a_ride_that_left_is_in_the_way_until_the_other_side_shows_what_became_of_it() {
        let mut lanes = server(3);
        lanes.leaves(EntityId(1), NEXT, RIDE);
        see(&mut lanes, (4, Tick(20)), Some((3, Tick(19))), &[]);
        assert_eq!(lanes.gone.len(), 1, "it is on its way");
        lanes.gone[0].taken = Some(Tick(22));
        see(&mut lanes, (4, Tick(21)), Some((3, Tick(21))), &[]);
        assert_eq!(lanes.gone.len(), 1, "that picture can be from before");
        see(&mut lanes, (4, Tick(23)), Some((3, Tick(22))), &[]);
        assert_eq!(lanes.gone.len(), 0);
    }
}
