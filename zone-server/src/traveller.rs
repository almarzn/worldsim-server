//! What goes with a player from one zone to another, and into the store.

use prost::Message;
use worldsim_core::{
    EntityId, Health, KindId, Lean, RideState, Shot, ShotNumber, StanceId, Tick, Vec3, Wish,
};
use worldsim_snapshots::Epoch;

use crate::{Drives, Leap, RideRecord, contacts::Met, hits::Taken};

/// The generated protobuf types.
pub(crate) mod proto {
    include!(concat!(env!("OUT_DIR"), "/worldsim.zone.v1.rs"));
}

/// All that a zone knows of a player, but for what it drives (`CarryInput` and `CarryLoad` of `proofs/gateway`).
#[derive(Clone, Debug, PartialEq)]
pub struct Traveller {
    pub position: Vec3,
    pub velocity: Vec3,
    pub heading: f32,
    pub wish: Wish,
    /// Of the last packet taken.
    pub connection: u64,
    pub sequence: u32,
    /// The tick of the last load: what was sent before does not count.
    pub loaded: Tick,
    /// When the player last said something.
    pub heard: Tick,
    pub health: Health,
    /// Set for one that lies there.
    pub out_since: Option<Tick>,
    pub up_since: Tick,
    /// The last shot answered.
    pub answered: ShotNumber,
    /// Accepted, and still to fire.
    pub waiting: Vec<Shot>,
    /// Until when it cannot fire again, and how it holds itself.
    pub fired: Option<(Tick, StanceId)>,
    /// The first tick without it, for a player that left the world. Its zone keeps it for when it comes back.
    pub asleep_since: Option<Tick>,
    /// The hits that it took from other zones. A kernel leaves it empty, and the border fills it in.
    pub taken: Taken,
}

impl Traveller {
    /// It left the world: any device may bring it back, whatever its number (`proofs/connection`).
    #[must_use]
    pub(crate) fn asleep(self, since: Tick) -> Self {
        Self {
            connection: 0,
            sequence: 0,
            wish: Wish::STAY.with_stance(self.wish.stance()),
            velocity: Vec3::default(),
            waiting: Vec::new(),
            fired: None,
            asleep_since: Some(since),
            ..self
        }
    }

    /// It comes back into the world at `now`.
    #[must_use]
    pub(crate) fn awake(self, now: Tick) -> Self {
        Self {
            loaded: self.asleep_since.unwrap_or(self.loaded),
            heard: now,
            up_since: now,
            asleep_since: None,
            ..self
        }
    }

    /// Read in the store by a new server, whose first tick with it is `now`.
    #[must_use]
    pub(crate) fn after_a_crash(self, now: Tick) -> Self {
        Self {
            loaded: now,
            heard: now,
            up_since: now,
            waiting: Vec::new(),
            fired: None,
            asleep_since: self.asleep_since.map(|_| now),
            ..self
        }
    }

    /// Without what changes even when nothing happens.
    pub(crate) fn for_the_store(self) -> Self {
        Self {
            sequence: 0,
            heard: Tick(0),
            ..self
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        self.to_proto().encode_to_vec()
    }

    /// `None` for bytes that say nothing that makes sense.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        Self::from_proto(proto::Traveller::decode(bytes).ok()?)
    }

    fn to_proto(&self) -> proto::Traveller {
        proto::Traveller {
            position: Some(to_point(self.position)),
            velocity: Some(to_point(self.velocity)),
            heading: self.heading,
            wish_east: self.wish.east(),
            wish_north: self.wish.north(),
            wish_stance: self.wish.stance().0.into(),
            connection: self.connection,
            sequence: self.sequence,
            loaded: self.loaded.0,
            heard: self.heard.0,
            health: self.health.percent().into(),
            out_since: self.out_since.map(|tick| tick.0),
            up_since: self.up_since.0,
            answered: self.answered.0,
            waiting: self
                .waiting
                .iter()
                .map(|shot| proto::Shot {
                    number: shot.number.0,
                    seen: shot.seen.0,
                    at: Some(to_point(shot.at)),
                })
                .collect(),
            fired: self.fired.map(|(until, stance)| proto::Fired {
                until: until.0,
                stance: stance.0.into(),
            }),
            asleep_since: self.asleep_since.map(|tick| tick.0),
            taken: self.taken.to_proto(),
        }
    }

    fn from_proto(from: proto::Traveller) -> Option<Self> {
        let stance = |number: u32| Some(StanceId(number.try_into().ok()?));
        Some(Self {
            position: from_point(from.position)?,
            velocity: from_point(from.velocity)?,
            heading: Some(from.heading).filter(|heading| heading.is_finite())?,
            wish: Wish::new(from.wish_east, from.wish_north)?
                .with_stance(stance(from.wish_stance)?),
            connection: from.connection,
            sequence: from.sequence,
            loaded: Tick(from.loaded),
            heard: Tick(from.heard),
            health: Health::new(from.health.try_into().ok()?)?,
            out_since: from.out_since.map(Tick),
            up_since: Tick(from.up_since),
            answered: ShotNumber(from.answered),
            waiting: from
                .waiting
                .into_iter()
                .map(|shot| {
                    Some(Shot {
                        number: ShotNumber(shot.number),
                        seen: Tick(shot.seen),
                        at: from_point(shot.at)?,
                    })
                })
                .collect::<Option<_>>()?,
            fired: match from.fired {
                Some(fired) => Some((Tick(fired.until), stance(fired.stance)?)),
                None => None,
            },
            asleep_since: from.asleep_since.map(Tick),
            taken: Taken::from_proto(from.taken),
        })
    }
}

/// A player on its way to another zone.
#[derive(Clone, Debug)]
pub(crate) struct Handover {
    pub(crate) entity: EntityId,
    pub(crate) epoch: Epoch,
    /// The last tick at which the zone before showed it.
    pub(crate) frozen_at: Tick,
    pub(crate) traveller: Traveller,
    /// The ride has an epoch of its own.
    pub(crate) drives: Option<(Drives, Epoch)>,
}

impl Handover {
    pub(crate) fn encode(&self) -> Vec<u8> {
        proto::Handover {
            entity: self.entity.0,
            epoch: self.epoch.0,
            frozen_at: self.frozen_at.0,
            traveller: Some(self.traveller.to_proto()),
            drives: self
                .drives
                .as_ref()
                .map(|(drives, epoch)| drives_to_proto(drives, *epoch)),
        }
        .encode_to_vec()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        let from = proto::Handover::decode(bytes).ok()?;
        Some(Self {
            entity: EntityId(from.entity),
            epoch: Epoch(from.epoch),
            frozen_at: Tick(from.frozen_at),
            traveller: Traveller::from_proto(from.traveller?)?,
            drives: match from.drives {
                Some(drives) => Some((drives_from_proto(&drives)?, Epoch(drives.epoch))),
                None => None,
            },
        })
    }
}

/// A ride that changes zone alone.
#[derive(Clone, Debug)]
pub(crate) struct Moving {
    pub(crate) ride: EntityId,
    pub(crate) epoch: Epoch,
    /// The last tick at which the zone before showed it.
    pub(crate) frozen_at: Tick,
    pub(crate) record: RideRecord,
}

impl Moving {
    pub(crate) fn encode(&self) -> Vec<u8> {
        proto::Moving {
            entity: self.ride.0,
            epoch: self.epoch.0,
            frozen_at: self.frozen_at.0,
            ride: Some(self.record.to_proto()),
        }
        .encode_to_vec()
    }

    /// `None` also for any other handover.
    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        let from = proto::Moving::decode(bytes).ok()?;
        Some(Self {
            ride: EntityId(from.entity),
            epoch: Epoch(from.epoch),
            frozen_at: Tick(from.frozen_at),
            record: RideRecord::from_proto(from.ride?)?,
        })
    }
}

impl RideRecord {
    pub(crate) fn encode(&self) -> Vec<u8> {
        self.to_proto().encode_to_vec()
    }

    fn to_proto(&self) -> proto::Ride {
        proto::Ride {
            seed: self.seed,
            at: Some(to_place(self.position, self.heading, self.lean)),
            home: self.home.as_ref().map(state_to_place),
        }
    }

    /// `None` for bytes that say nothing that makes sense, and for those of a ride that is no more, which are empty.
    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        Self::from_proto(proto::Ride::decode(bytes).ok()?)
    }

    fn from_proto(from: proto::Ride) -> Option<Self> {
        let at = from_place(from.at?)?;
        Some(Self {
            seed: from.seed,
            position: at.position,
            heading: at.heading,
            lean: at.lean,
            home: from.home.and_then(from_place),
        })
    }
}

fn to_place(position: Vec3, heading: f32, lean: Lean) -> proto::Place {
    proto::Place {
        position: Some(to_point(position)),
        heading,
        pitch: lean.pitch,
        roll: lean.roll,
    }
}

pub(crate) fn state_to_place(state: &RideState) -> proto::Place {
    to_place(state.position, state.heading, state.lean)
}

/// Of a ride that stands.
pub(crate) fn from_place(from: proto::Place) -> Option<RideState> {
    let numbers = [from.heading, from.pitch, from.roll];
    let position = from_point(from.position)?;
    numbers
        .iter()
        .all(|number| number.is_finite())
        .then_some(RideState {
            // The universe says it, from the seed.
            kind: KindId::default(),
            position,
            velocity: Vec3::default(),
            heading: from.heading,
            lean: Lean {
                pitch: from.pitch,
                roll: from.roll,
            },
        })
}

fn drives_to_proto(drives: &Drives, epoch: Epoch) -> proto::Drives {
    let Drives { state, leap, .. } = drives;
    proto::Drives {
        id: drives.id.0,
        seed: drives.seed,
        position: Some(to_point(state.position)),
        velocity: Some(to_point(state.velocity)),
        heading: state.heading,
        pitch: state.lean.pitch,
        roll: state.lean.roll,
        slides: drives.slides,
        at: drives.at.0,
        leaves: drives.leaves,
        placed: drives.placed.0,
        bank: drives.bank,
        last_velocity: Some(to_point(drives.velocity)),
        pace: Some(to_point(drives.pace)),
        quiet: drives.quiet.into(),
        leap: Some(proto::Leap {
            from: leap.from,
            up: leap.up,
            since: leap.since,
            pace: leap.pace,
            quiet: leap.quiet,
            thrown: leap.thrown,
        }),
        touches: drives.touches.iter().map(|id| id.0).collect(),
        epoch: epoch.0,
        home: drives.home.as_ref().map(state_to_place),
        met: Some(drives.met.to_proto()),
    }
}

fn drives_from_proto(from: &proto::Drives) -> Option<Drives> {
    let leap = from.leap?;
    let numbers = [
        from.heading,
        from.pitch,
        from.roll,
        from.bank,
        leap.from,
        leap.up,
        leap.since,
        leap.pace,
        leap.quiet,
        leap.thrown,
    ];
    if !numbers.iter().all(|number| number.is_finite()) {
        return None;
    }
    Some(Drives {
        id: EntityId(from.id),
        seed: from.seed,
        state: RideState {
            // The universe says it, from the seed.
            kind: KindId::default(),
            position: from_point(from.position)?,
            velocity: from_point(from.velocity)?,
            heading: from.heading,
            lean: Lean {
                pitch: from.pitch,
                roll: from.roll,
            },
        },
        home: from.home.and_then(from_place),
        slides: from.slides,
        at: Tick(from.at),
        leaves: from.leaves,
        placed: Tick(from.placed),
        bank: from.bank,
        velocity: from_point(from.last_velocity)?,
        pace: from_point(from.pace)?,
        quiet: from.quiet.try_into().ok()?,
        leap: Leap {
            from: leap.from,
            up: leap.up,
            since: leap.since,
            pace: leap.pace,
            quiet: leap.quiet,
            thrown: leap.thrown,
        },
        touches: from.touches.iter().copied().map(EntityId).collect(),
        met: match &from.met {
            Some(met) => Met::from_proto(met)?,
            None => Met::default(),
        },
    })
}

pub(crate) fn to_point(at: Vec3) -> proto::Point {
    proto::Point {
        x: at.x,
        y: at.y,
        z: at.z,
    }
}

pub(crate) fn from_point(point: Option<proto::Point>) -> Option<Vec3> {
    let proto::Point { x, y, z } = point?;
    [x, y, z]
        .iter()
        .all(|number| number.is_finite())
        .then(|| Vec3::new(x, y, z))
}
