//! One round: what each player gets of the states that came since the round before.

use std::collections::{BTreeMap, BTreeSet};

use worldsim_core::{EntityId, EntityState, ShotNumber, Tick};
use worldsim_network::{ConnectionId, EncodedEntity, MAX_DATAGRAM, ZoneEntity, encode_state};

use crate::nearby::{Found, Nearby, Point};

/// A player sees entities up to this far, in meters.
pub const SIGHT: f32 = 300.0;

/// The entity is left out of the states that are this many ticks behind the newest one.
const LATE: u64 = 5;
/// The gateway forgets an entity that no state has named for this many ticks.
const FORGOTTEN: u64 = 20;

struct Heard {
    entity: ZoneEntity,
    tick: Tick,
    /// The first tick heard with the same connection in control.
    controlled_since: Tick,
    /// Came since the last round.
    fresh: bool,
}

/// The newest state heard of each entity.
#[derive(Default)]
pub(crate) struct Heards {
    entities: BTreeMap<EntityId, Heard>,
    fresh: BTreeSet<EntityId>,
    newest: Tick,
    /// A tick later than any before came since the last round, with entities or without.
    ticked: bool,
}

impl Heards {
    /// Takes the states that are newer than what it has. Calls `taken` for each connection that did not have its
    /// entity in the state before.
    pub(crate) fn hear(
        &mut self,
        tick: Tick,
        states: Vec<ZoneEntity>,
        mut taken: impl FnMut(EntityId, ConnectionId),
    ) {
        if tick.0 + LATE < self.newest.0 {
            return;
        }
        if tick > self.newest {
            self.newest = tick;
            self.ticked = true;
        }
        for entity in states {
            let id = entity.state.id;
            let before = self.entities.get(&id);
            if before.is_some_and(|heard| heard.tick >= tick) {
                continue;
            }
            let connection = |one: &ZoneEntity| one.controlled.map(|by| by.connection);
            let controlled_since = before
                .filter(|heard| connection(&heard.entity) == connection(&entity))
                .map_or(tick, |heard| heard.controlled_since);
            if controlled_since == tick
                && let Some(connection) = connection(&entity)
            {
                taken(id, connection);
            }
            self.entities.insert(
                id,
                Heard {
                    entity,
                    tick,
                    controlled_since,
                    fresh: true,
                },
            );
            self.fresh.insert(id);
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.entities.len()
    }

    pub(crate) fn has_news(&self) -> bool {
        self.ticked || !self.fresh.is_empty()
    }

    /// What this round may send. It takes the news: the next round only has what comes after.
    pub(crate) fn round(&mut self) -> Round {
        let newest = self.newest;
        self.ticked = false;
        self.entities
            .retain(|_, heard| heard.tick.0 + FORGOTTEN >= newest.0);
        let mut shares = Vec::with_capacity(self.fresh.len());
        let mut points = Vec::with_capacity(self.fresh.len());
        // In the order of the IDs, so that the slots are too.
        for id in std::mem::take(&mut self.fresh) {
            let Some(heard) = self.entities.get_mut(&id) else {
                continue;
            };
            heard.fresh = false;
            points.push(point(&heard.entity.state, shares.len()));
            shares.push(Share::new(&heard.entity.state, heard.tick));
        }
        let total: usize = shares.iter().map(|share| share.encoded.size()).sum();
        Round {
            newest,
            // At least 1, so that it can divide.
            typical_size: (total / shares.len().max(1)).max(1),
            nearby: Nearby::build(points),
            shares,
        }
    }

    /// The connection that has the entity, as the zone says, and the first tick heard that says so. It may be through
    /// another gateway.
    pub(crate) fn controller(&self, id: EntityId) -> Option<(ConnectionId, Tick)> {
        let heard = self.own(id)?;
        let connection = heard.entity.controlled?.connection;
        Some((connection, heard.controlled_since))
    }

    fn own(&self, id: EntityId) -> Option<&Heard> {
        self.entities.get(&id)
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a zone has far fewer entities than that"
)]
fn point(state: &EntityState, slot: usize) -> Point {
    Point {
        at: [state.position.x, state.position.y],
        slot: slot as u32,
    }
}

/// What a round sends of one entity.
struct Share {
    id: EntityId,
    tick: Tick,
    encoded: EncodedEntity,
}

impl Share {
    fn new(state: &EntityState, tick: Tick) -> Self {
        Self {
            id: state.id,
            tick,
            encoded: EncodedEntity::new(state),
        }
    }
}

pub(crate) struct Round {
    newest: Tick,
    shares: Vec<Share>,
    nearby: Nearby,
    typical_size: usize,
}

/// The bytes of a datagram that are not entities, at most: 3 around the state, 9 of tick, 6 of input and 6 of shot.
const AROUND_ENTITIES: usize = 24;

impl Round {
    /// Hands to `send` the datagrams for the player of `entity`: its own entity first, then the nearest ones, as long
    /// as they and their headers of `header` bytes fit in `budget` bytes.
    #[expect(clippy::too_many_arguments, reason = "all of one player")]
    pub(crate) fn datagrams(
        &self,
        heard: &Heards,
        entity: EntityId,
        connection: ConnectionId,
        budget: usize,
        header: usize,
        space: &mut Vec<Found>,
        mut send: impl FnMut(&[u8]),
    ) {
        // A player with no entity still has to learn the tick: the zone ignores input from before it last loaded.
        let Some(own) = heard.own(entity) else {
            encode_state(self.newest, None, ShotNumber(0), [], send);
            return;
        };
        let controlled = own.entity.controlled;
        let applied = controlled
            .filter(|by| by.connection == connection)
            .map(|by| by.sequence);
        // Shots keep their numbers from one connection to the next.
        let shot = controlled.map_or(ShotNumber(0), |by| by.shot);
        let position = own.entity.state.position;
        // One more than fits, and one for the player's own entity.
        let most = budget / self.typical_size + 2;
        let found = self
            .nearby
            .nearest([position.x, position.y], SIGHT, most, space);

        let own = Share::new(&own.entity.state, own.tick);
        let others = found
            .iter()
            .map(|one| &self.shares[one.slot()])
            .filter(|share| share.id != entity);
        // For each tick, the bytes in its last datagram and its entities, the player's own first. Almost always there is
        // only one tick.
        let mut groups: Vec<(Tick, usize, Vec<&EncodedEntity>)> = Vec::new();
        let mut spent = 0;
        for share in std::iter::once(&own).chain(others) {
            let size = share.encoded.size();
            let group = groups.iter().position(|(tick, ..)| *tick == share.tick);
            let used = group.map_or(MAX_DATAGRAM, |group| groups[group].1);
            let opens = used + size > MAX_DATAGRAM;
            let (used, cost) = if opens {
                (AROUND_ENTITIES + size, header + AROUND_ENTITIES + size)
            } else {
                (used + size, size)
            };
            if spent + cost > budget {
                break;
            }
            spent += cost;
            if let Some(group) = group {
                groups[group].1 = used;
                groups[group].2.push(&share.encoded);
            } else {
                let mut entities = Vec::with_capacity(found.len() + 1);
                entities.push(&share.encoded);
                groups.push((share.tick, used, entities));
            }
        }

        // The player's own entity is in the first group.
        for (n, (tick, _, entities)) in groups.into_iter().enumerate() {
            let applied = applied.filter(|_| n == 0);
            let shot = if n == 0 { shot } else { ShotNumber(0) };
            encode_state(tick, applied, shot, entities, &mut send);
        }
    }
}
