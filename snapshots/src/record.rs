//! What the records hold.

use prost::Message;
use worldsim_core::{Vec3, ZoneId};

use crate::{GroupId, Stored, Version};

mod wire {
    include!(concat!(env!("OUT_DIR"), "/worldsim.snapshots.v1.rs"));
}

/// How many times a group was given to a server. A server that loads a group takes the next one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Epoch(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Group {
    pub zone: ZoneId,
    pub epoch: Epoch,
}

/// It names no zone: see "Groups stay together" in `docs/architecture.md`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entity {
    pub group: GroupId,
    /// Of the group, for the server that wrote this. A server that finds its own epoch here wrote it itself.
    pub epoch: Epoch,
    /// The player went away. No server loads the entity until the player is back.
    pub away: bool,
    /// `None` until the first save.
    pub saved: Option<Saved>,
}

/// What a crash does not take from an entity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Saved {
    pub position: Vec3,
    /// Radians from the east, counterclockwise.
    pub heading: f32,
}

/// The number of the last connection of a player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Connection(pub u64);

/// Who wrote a lease last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Holder(pub(crate) u64);

pub trait Record: Sized {
    fn encode(&self) -> Vec<u8>;

    /// `None` if the bytes are not such a record.
    fn decode(bytes: &[u8]) -> Option<Self>;

    /// `None` also when there is no record.
    fn read(stored: Option<&Stored>) -> Option<(Version, Self)> {
        let stored = stored?;
        Some((stored.version, Self::decode(&stored.value)?))
    }
}

impl Record for Group {
    fn encode(&self) -> Vec<u8> {
        wire::Group {
            zone: self.zone.0,
            epoch: self.epoch.0,
        }
        .encode_to_vec()
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let group = wire::Group::decode(bytes).ok()?;
        Some(Self {
            zone: ZoneId(group.zone),
            epoch: Epoch(group.epoch),
        })
    }
}

impl Record for Entity {
    fn encode(&self) -> Vec<u8> {
        wire::Entity {
            group: self.group.0,
            epoch: self.epoch.0,
            away: self.away,
            state: self.saved.map(|saved| wire::State {
                x: saved.position.x,
                y: saved.position.y,
                z: saved.position.z,
                heading: saved.heading,
            }),
        }
        .encode_to_vec()
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let entity = wire::Entity::decode(bytes).ok()?;
        let saved = match entity.state {
            None => None,
            Some(wire::State { x, y, z, heading }) => {
                let finite = [x, y, z, heading].iter().all(|value| value.is_finite());
                Some(finite.then_some(Saved {
                    position: Vec3::new(x, y, z),
                    heading,
                })?)
            }
        };
        Some(Self {
            group: GroupId(entity.group),
            epoch: Epoch(entity.epoch),
            away: entity.away,
            saved,
        })
    }
}

impl Record for Connection {
    fn encode(&self) -> Vec<u8> {
        wire::Connection { number: self.0 }.encode_to_vec()
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        Some(Self(wire::Connection::decode(bytes).ok()?.number))
    }
}

impl Record for Holder {
    fn encode(&self) -> Vec<u8> {
        wire::Lease { holder: self.0 }.encode_to_vec()
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        Some(Self(wire::Lease::decode(bytes).ok()?.holder))
    }
}
