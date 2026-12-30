//! The lanes that this zone shares with others: what each side shows the other of the rides there.
//!
//! It is `proofs/lane` and `proofs/lane-switch` in code, and [`crate::passers`] carries the rides. A ride that left stays
//! in the way of those behind it until its new zone shows it, and a new server lets no ride leave before the other side
//! says that it hears it. After a change of map, a zone drives nothing on what it got before all who can have rides there
//! have shown them.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use prost::Message;
use worldsim_bus::{Edge, Passing, ZoneBus};
use worldsim_core::{EntityId, TICKS_PER_SECOND, Tick, ZoneId};

use crate::{Kernel, LetGo, OnLane, ground::CEDES_FOR, traveller::proto};

/// Of whichever server of a zone, from its start on. A later one is always higher.
type Moment = (u32, Tick);

/// How long a zone answers one that asked: a second.
const ANSWERS_FOR: u64 = TICKS_PER_SECOND;
/// A ride that left stands until its new zone drives it. That takes 3 ticks, and those behind need not brake for so little.
/// After twice that, they do.
const SOON: u64 = 6;
/// The most pictures of one zone that wait for those of another: 2 s of them.
const MOST_WAITING: usize = 40;

pub(crate) struct SharedLanes {
    zone: ZoneId,
    /// The number of this server.
    pub(crate) server: u32,
    /// The one of each zone that this one goes by. It counts until the next, however long that takes: `KeepLast` of the
    /// model.
    pictures: BTreeMap<ZoneId, Picture>,
    /// Newer ones that do not count yet, in the order in which they were made.
    waiting: BTreeMap<ZoneId, VecDeque<Picture>>,
    /// The zones that said once that they heard this server. No later server of them takes a ride from the servers before
    /// this one.
    open: BTreeSet<ZoneId>,
    /// `gone` of the model.
    gone: Vec<Gone>,
    /// The picture of each zone that made this one forget a ride that it had shown to a third zone. `needs` of the model.
    after: BTreeMap<ZoneId, Moment>,
    /// The last change of map.
    redrawn: Option<Tick>,
    /// Those who shared lanes with this zone before it. They may still show its rides.
    before: BTreeSet<ZoneId>,
}

#[derive(Debug)]
struct Picture {
    at: Moment,
    /// The newest picture that this zone had from the other one.
    heard: Option<Moment>,
    rides: Vec<(EntityId, OnLane)>,
    /// `gifts` of the model, on the ground of this zone.
    on_their_way: Vec<EntityId>,
    after: BTreeMap<ZoneId, Moment>,
    asks: bool,
}

struct Gone {
    ride: EntityId,
    to: ZoneId,
    at: OnLane,
    /// The last tick at which it was here.
    left: Tick,
    /// `gift` of the model: it did not just cross a cut of the map that counts now. The zone that has its place now must wait
    /// for it, whoever it went to.
    given: bool,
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
            waiting: BTreeMap::new(),
            open: BTreeSet::new(),
            gone: Vec::new(),
            after: BTreeMap::new(),
            redrawn: None,
            before: BTreeSet::new(),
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

    /// `left` is the last tick at which it was here.
    pub(crate) fn leaves(&mut self, ride: EntityId, gone: &LetGo, left: Tick) {
        self.gone.retain(|gone| gone.ride != ride);
        self.gone.push(Gone {
            ride,
            to: gone.to,
            at: gone.at,
            left,
            given: !gone.crosses,
            taken: None,
        });
    }

    /// A ride of another zone is here now.
    pub(crate) fn comes(&mut self, ride: EntityId) {
        self.gone.retain(|gone| gone.ride != ride);
    }

    /// Another map counts from this tick on.
    pub(crate) fn redraw(&mut self, now: Tick) {
        self.redrawn = Some(now);
        self.before.extend(self.pictures.keys());
        for gone in &mut self.gone {
            gone.given = true;
        }
    }

    pub(crate) fn is_redrawn_at(&self, tick: Tick) -> bool {
        self.redrawn == Some(tick)
    }

    /// Pictures come late, or twice. Only a newer one counts.
    pub(crate) fn hear(&mut self, edge: &Edge) {
        let Some(picture) = Picture::decode(&edge.payload) else {
            return;
        };
        let waiting = self.waiting.entry(edge.from).or_default();
        let place = waiting.partition_point(|other| other.at < picture.at);
        waiting.insert(place, picture);
        if waiting.len() > MOST_WAITING {
            waiting.pop_front();
        }
    }

    /// Before the tick `next`: goes by the newest picture of each zone that can count.
    pub(crate) fn see(&mut self, kernel: &impl Kernel, next: Tick) {
        let around: BTreeSet<ZoneId> = kernel.lane_zones().into_iter().collect();
        let unsettled = kernel.unsettled_lanes();
        self.pictures.retain(|&zone, picture| {
            let counts = !picture.rides.is_empty()
                || unsettled.contains(&zone)
                || self.gone.iter().any(|gone| gone.to == zone);
            around.contains(&zone) || counts || self.before.contains(&zone)
        });
        for (zone, place) in self.to_see(&around, next) {
            let waiting = self.waiting.entry(zone).or_default();
            let newest = waiting.drain(..=place).next_back();
            if let Some(picture) = newest {
                self.go_by(kernel, zone, picture);
            }
        }
    }

    /// The newest pictures that can count together, and that nobody has gone by yet. Two can need each other.
    fn to_see(&self, around: &BTreeSet<ZoneId>, next: Tick) -> BTreeMap<ZoneId, usize> {
        let last = |zone: &ZoneId| self.pictures.get(zone).map(|picture| picture.at);
        let mut newest: BTreeMap<ZoneId, usize> = BTreeMap::new();
        for (zone, waiting) in &self.waiting {
            // One of a later tick can go by a map that does not count here yet.
            let due = waiting.iter().rposition(|picture| picture.at.1 <= next);
            newest.extend(due.map(|place| (*zone, place)));
        }
        loop {
            let before = newest.clone();
            for (zone, place) in &before {
                let picture = &self.waiting[zone][*place];
                let is_there = |(other, needs): (&ZoneId, &Moment)| {
                    let seen = before
                        .get(other)
                        .map(|&place| self.waiting[other][place].at);
                    let matters = around.contains(other) || self.pictures.contains_key(other);
                    !matters || last(other).max(seen).is_some_and(|at| at >= *needs)
                };
                let is_new = last(zone).is_none_or(|last| last < picture.at);
                if !is_new || *place == 0 && !picture.after.iter().all(is_there) {
                    newest.remove(zone);
                } else if !picture.after.iter().all(is_there) {
                    newest.insert(*zone, place - 1);
                }
            }
            if newest == before {
                return newest;
            }
        }
    }

    fn go_by(&mut self, kernel: &impl Kernel, from: ZoneId, picture: Picture) {
        let shown = |gone: &Gone| {
            gone.to == from
                && gone.taken.is_some_and(|taken| {
                    // It heard this zone after it took the ride.
                    let heard = picture.heard;
                    heard.is_some_and(|heard| heard >= (self.server, taken))
                })
        };
        // Another zone goes by what this one says of it.
        let third = |gone: &Gone| {
            let owner = kernel.owner_on_lane(&gone.at).filter(|_| gone.given);
            let others = kernel.behind_on_lane(&gone.at).into_iter().chain(owner);
            others
                .into_iter()
                .any(|zone| zone != self.zone && zone != from)
        };
        if self.gone.iter().any(|gone| shown(gone) && third(gone)) {
            self.after.insert(from, picture.at);
        }
        self.gone.retain(|gone| !shown(gone));
        self.pictures.insert(from, picture);
        if self.is_heard_by(from) {
            self.open.insert(from);
        }
    }

    /// Before the tick `next`, once the news are in and the rides that came are here: tells the traffic. `on_its_way` says
    /// whether no zone has said yet that it took a ride.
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
        if self
            .redrawn
            .is_some_and(|redrawn| next.0 >= redrawn.0 + CEDES_FOR)
        {
            self.before.clear();
        }
        self.after
            .retain(|_, at| next.0.saturating_sub(at.1.0) < CEDES_FOR);
        let unsettled = kernel.unsettled_lanes();
        let mut own = self.gone.iter().map(|gone| kernel.owner_on_lane(&gone.at));
        if !unsettled.is_empty()
            && own.all(|owner| owner != Some(self.zone))
            && unsettled.iter().all(|zone| self.is_settled(kernel, *zone))
        {
            kernel.settle_lanes();
        }
        let shown = self.pictures.values().flat_map(|picture| &picture.rides);
        let gone = self.gone.iter().map(|gone| (gone.ride, gone.now(next)));
        kernel.see_lanes(&self.open, shown.copied().chain(gone).collect());
    }

    /// Whether every ride that a zone had where this one drives now is here.
    fn is_settled(&self, kernel: &impl Kernel, zone: ZoneId) -> bool {
        self.pictures.get(&zone).is_some_and(|picture| {
            let ways = &picture.on_their_way;
            self.redrawn.is_none_or(|redrawn| picture.at.1 >= redrawn)
                && ways.iter().all(|&ride| kernel.has_in_traffic(ride))
        })
    }

    /// After the tick. All rides that came must be in the world.
    pub(crate) fn show(&self, bus: &mut impl ZoneBus, kernel: &impl Kernel) {
        let now = kernel.tick();
        let around = kernel.lane_zones();
        // Someone still goes by a picture that the other one must replace.
        let mut asks: BTreeSet<ZoneId> = kernel.unsettled_lanes().into_iter().collect();
        asks.extend(
            self.before
                .iter()
                .chain(self.gone.iter().map(|gone| &gone.to)),
        );
        let holds =
            |(zone, picture): (&ZoneId, &Picture)| (!picture.rides.is_empty()).then_some(*zone);
        asks.extend(self.pictures.iter().filter_map(holds));
        let asked = self.pictures.iter().filter(|(_, picture)| {
            picture.asks && now.0.saturating_sub(picture.at.1.0) < ANSWERS_FOR
        });
        let mut all: BTreeSet<ZoneId> = asked.map(|(&zone, _)| zone).collect();
        all.extend(around.iter().chain(&asks));
        all.remove(&self.zone);
        let gone = self.gone.iter().map(|gone| (gone.ride, gone.now(now)));
        let mut rides: BTreeMap<ZoneId, Vec<(EntityId, OnLane)>> = BTreeMap::new();
        for (ride, at) in kernel.show_lanes().into_iter().chain(gone) {
            if let Some(zone) = kernel.behind_on_lane(&at) {
                rides.entry(zone).or_default().push((ride, at));
            }
        }
        for to in all {
            let given = |gone: &&Gone| gone.given && kernel.owner_on_lane(&gone.at) == Some(to);
            let picture = Picture {
                at: (self.server, now),
                heard: self.pictures.get(&to).map(|picture| picture.at),
                rides: rides.remove(&to).unwrap_or_default(),
                on_their_way: self
                    .gone
                    .iter()
                    .filter(given)
                    .map(|gone| gone.ride)
                    .collect(),
                after: self.after.clone(),
                asks: asks.contains(&to) && !around.contains(&to),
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

impl Gone {
    /// Where it is at this tick, as far as this zone knows.
    fn now(&self, tick: Tick) -> OnLane {
        let waits = tick.0.saturating_sub(self.left.0) > SOON;
        OnLane {
            speed: if waits { 0.0 } else { self.at.speed },
            ..self.at
        }
    }
}

impl Picture {
    fn encode(&self) -> Vec<u8> {
        let moment = |(server, tick): Moment| proto::Moment {
            server,
            tick: tick.0,
        };
        let ride = |(id, ride): &(EntityId, OnLane)| proto::OnLane {
            lane: ride.lane,
            rear: ride.rear,
            front: ride.front,
            speed: ride.speed,
            ride: id.0,
        };
        let after = |(zone, &at): (&ZoneId, &Moment)| proto::Seen {
            zone: zone.0,
            at: Some(moment(at)),
        };
        proto::Lanes {
            at: Some(moment(self.at)),
            heard: self.heard.map(moment),
            rides: self.rides.iter().map(ride).collect(),
            on_their_way: self.on_their_way.iter().map(|ride| ride.0).collect(),
            after: self.after.iter().map(after).collect(),
            asks: self.asks,
        }
        .encode_to_vec()
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let from = proto::Lanes::decode(bytes).ok()?;
        let moment = |moment: proto::Moment| (moment.server, Tick(moment.tick));
        let ride = |ride: proto::OnLane| {
            let numbers = [ride.rear, ride.front, ride.speed];
            let at = OnLane {
                lane: ride.lane,
                rear: ride.rear,
                front: ride.front,
                speed: ride.speed,
            };
            let finite = numbers.iter().all(|it| it.is_finite());
            finite.then_some((EntityId(ride.ride), at))
        };
        let after = |seen: proto::Seen| Some((ZoneId(seen.zone), moment(seen.at?)));
        Some(Self {
            at: moment(from.at?),
            heard: from.heard.map(moment),
            rides: from.rides.into_iter().map(ride).collect::<Option<_>>()?,
            on_their_way: from.on_their_way.into_iter().map(EntityId).collect(),
            after: from.after.into_iter().map(after).collect::<Option<_>>()?,
            asks: from.asks,
        })
    }
}

#[cfg(test)]
mod tests {
    use worldsim_core::{Record, Vec3};

    use super::*;
    use crate::{Body, OpenGround};

    const HERE: ZoneId = ZoneId(0);
    const NEXT: ZoneId = ZoneId(1);
    const THIRD: ZoneId = ZoneId(2);
    const RIDE: OnLane = OnLane {
        lane: 3,
        rear: 28.0,
        front: 32.0,
        speed: 5.0,
    };

    fn picture(at: Moment, heard: Option<Moment>, rides: &[OnLane]) -> Picture {
        let rides = rides.iter().map(|&at| (EntityId(1), at));
        Picture {
            at,
            heard,
            rides: rides.collect(),
            on_their_way: Vec::new(),
            after: BTreeMap::new(),
            asks: false,
        }
    }

    /// Nothing in it shares a lane.
    fn ground() -> OpenGround {
        let body = Body::new(0.4, 1.8, 4.0).unwrap();
        OpenGround::new(body, Vec3::default(), Tick(0))
    }

    fn hear(lanes: &mut SharedLanes, from: ZoneId, picture: &Picture) {
        lanes.hear(&Edge {
            from,
            to: HERE,
            payload: picture.encode(),
        });
        // In a kernel without traffic, no zone is next to this one.
        lanes.before.extend([NEXT, THIRD]);
        lanes.see(&ground(), Tick(100));
    }

    fn see(lanes: &mut SharedLanes, at: Moment, heard: Option<Moment>, rides: &[OnLane]) {
        hear(lanes, NEXT, &picture(at, heard, rides));
    }

    fn shown(lanes: &SharedLanes, zone: ZoneId) -> Vec<OnLane> {
        let rides = lanes.pictures[&zone].rides.iter();
        rides.map(|&(_, at)| at).collect()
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
        assert_eq!(shown(&lanes, NEXT), [RIDE]);
        see(&mut lanes, (4, Tick(21)), None, &[]);
        assert_eq!(shown(&lanes, NEXT), []);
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
        let gone = LetGo {
            number: 0,
            to: NEXT,
            saved: Record::default(),
            at: RIDE,
            crosses: true,
        };
        lanes.leaves(EntityId(1), &gone, Tick(18));
        see(&mut lanes, (4, Tick(20)), Some((3, Tick(19))), &[]);
        assert_eq!(lanes.gone.len(), 1, "it is on its way");
        lanes.gone[0].taken = Some(Tick(22));
        see(&mut lanes, (4, Tick(21)), Some((3, Tick(21))), &[]);
        assert_eq!(lanes.gone.len(), 1, "that picture can be from before");
        see(&mut lanes, (4, Tick(23)), Some((3, Tick(22))), &[]);
        assert_eq!(lanes.gone.len(), 0);
    }

    /// `broken-out-of-order` of the model.
    #[test]
    fn a_picture_that_forgot_a_ride_waits_for_the_one_that_shows_it() {
        let mut lanes = server(3);
        see(&mut lanes, (4, Tick(20)), None, &[RIDE]);
        hear(&mut lanes, THIRD, &picture((5, Tick(20)), None, &[]));
        let mut forgot = picture((4, Tick(22)), None, &[]);
        forgot.after.insert(THIRD, (5, Tick(21)));
        hear(&mut lanes, NEXT, &forgot);
        assert_eq!(shown(&lanes, NEXT), [RIDE]);
        hear(&mut lanes, THIRD, &picture((5, Tick(21)), None, &[RIDE]));
        assert_eq!(shown(&lanes, NEXT), []);
        assert_eq!(shown(&lanes, THIRD), [RIDE]);
    }

    /// The map that it was made with may not count here yet.
    #[test]
    fn a_picture_of_a_tick_to_come_waits_for_it() {
        let mut lanes = server(3);
        see(&mut lanes, (4, Tick(101)), None, &[RIDE]);
        assert!(lanes.pictures.is_empty());
        lanes.see(&ground(), Tick(101));
        assert_eq!(shown(&lanes, NEXT), [RIDE]);
    }

    /// `broken-too-early` and `broken-without-the-rides` of the model.
    #[test]
    fn a_zone_is_settled_once_it_has_the_rides_that_were_on_their_way() {
        let mut lanes = server(3);
        lanes.redraw(Tick(30));
        see(&mut lanes, (4, Tick(29)), None, &[]);
        assert!(!lanes.is_settled(&ground(), NEXT));
        let mut later = picture((4, Tick(30)), None, &[]);
        later.on_their_way.push(EntityId(7));
        hear(&mut lanes, NEXT, &later);
        assert!(!lanes.is_settled(&ground(), NEXT));
        see(&mut lanes, (4, Tick(31)), None, &[]);
        assert!(lanes.is_settled(&ground(), NEXT));
    }
}
