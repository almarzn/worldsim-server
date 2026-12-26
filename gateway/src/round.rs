//! One round: what each player gets of the states that came since the round before.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
};

use worldsim_core::{EntityId, EntityState, ShotNumber, Tick};
use worldsim_network::{ConnectionId, EncodedEntity, MAX_DATAGRAM, ZoneEntity, encode_state};

use crate::{
    BURST,
    nearby::{Found, Nearby, Point},
    turns::{Desk, Turns},
};

/// A player sees entities up to this far, in meters.
pub const SIGHT: f32 = 300.0;

/// The entity is left out of the states that are this many ticks behind the newest one.
const LATE: u64 = 5;
/// The gateway forgets an entity that no state has named for this many ticks.
const FORGOTTEN: u64 = 20;
/// Unless the whole zone went silent. Then a new server has this long to bring the entity back: 15 s.
const AWAITED: u64 = 300;

struct Heard {
    entity: ZoneEntity,
    tick: Tick,
    /// The zone server that said so.
    from: SocketAddr,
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
    /// The newest tick of each zone server.
    zones: BTreeMap<SocketAddr, Tick>,
    newest: Tick,
    /// A tick later than any before came since the last round, with entities or without.
    ticked: bool,
}

impl Heards {
    /// Takes the states that are newer than what it has. Calls `taken` for each connection that did not have its
    /// entity in the state before.
    pub(crate) fn hear(
        &mut self,
        from: SocketAddr,
        tick: Tick,
        states: Vec<ZoneEntity>,
        mut taken: impl FnMut(EntityId, ConnectionId),
    ) {
        if tick.0 + LATE < self.newest.0 {
            return;
        }
        let of_the_zone = self.zones.entry(from).or_default();
        *of_the_zone = tick.max(*of_the_zone);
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
                    from,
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
        let zones = &self.zones;
        self.entities.retain(|_, heard| {
            let kept = if is_silent(zones, heard.from, newest) {
                AWAITED
            } else {
                FORGOTTEN
            };
            heard.tick.0 + kept >= newest.0
        });
        let mut shares = Vec::with_capacity(self.fresh.len());
        let mut points = Vec::with_capacity(self.fresh.len());
        let mut ids = Vec::with_capacity(self.fresh.len());
        // In the order of the IDs, so that the slots are too.
        for id in std::mem::take(&mut self.fresh) {
            let Some(heard) = self.entities.get_mut(&id) else {
                continue;
            };
            heard.fresh = false;
            ids.push(id);
            points.push(point(&heard.entity.state, shares.len()));
            shares.push(Share::new(&heard.entity.state, heard.tick));
        }
        let total: usize = shares.iter().map(|share| share.encoded.size()).sum();
        Round {
            newest,
            // At least 1, so that it can divide.
            typical_size: (total / shares.len().max(1)).max(1),
            nearby: Nearby::build(points),
            ids,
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

    /// The zone server that sent its newest state, unless that was long ago.
    pub(crate) fn zone_of(&self, id: EntityId) -> Option<SocketAddr> {
        self.own(id)
            .filter(|heard| heard.tick.0 + FORGOTTEN >= self.newest.0)
            .map(|heard| heard.from)
    }

    fn own(&self, id: EntityId) -> Option<&Heard> {
        self.entities.get(&id)
    }
}

/// The other zones go on without it.
fn is_silent(zones: &BTreeMap<SocketAddr, Tick>, zone: SocketAddr, newest: Tick) -> bool {
    zones.get(&zone).is_none_or(|last| last.0 + LATE < newest.0)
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
    tick: Tick,
    encoded: EncodedEntity,
}

impl Share {
    fn new(state: &EntityState, tick: Tick) -> Self {
        Self {
            tick,
            encoded: EncodedEntity::new(state),
        }
    }
}

pub(crate) struct Round {
    newest: Tick,
    /// Of the shares, in order.
    ids: Vec<EntityId>,
    shares: Vec<Share>,
    nearby: Nearby,
    typical_size: usize,
}

/// For the work of [`Round::datagrams`]. It can be used again.
#[derive(Default)]
pub(crate) struct Space {
    found: Vec<Found>,
    desk: Desk,
}

/// What one player gets in one round.
struct Parcel<'a> {
    budget: usize,
    /// Of each datagram.
    header: usize,
    spent: usize,
    /// About how many entities the budget has room for.
    fits: usize,
    /// For each tick, the bytes in its last datagram and its entities. Almost always there is only one tick.
    groups: Vec<(Tick, usize, Vec<&'a EncodedEntity>)>,
}

impl<'a> Parcel<'a> {
    fn new(budget: usize, header: usize, fits: usize) -> Self {
        Self {
            budget,
            header,
            spent: 0,
            fits,
            groups: Vec::new(),
        }
    }

    /// `false` if there is no room left for it.
    fn add(&mut self, share: &'a Share) -> bool {
        let size = share.encoded.size();
        let group = self
            .groups
            .iter()
            .position(|(tick, ..)| *tick == share.tick);
        let used = group.map_or(MAX_DATAGRAM, |group| self.groups[group].1);
        let opens = used + size > MAX_DATAGRAM;
        let (used, cost) = if opens {
            (AROUND_ENTITIES + size, self.header + AROUND_ENTITIES + size)
        } else {
            (used + size, size)
        };
        if self.spent + cost > self.budget {
            return false;
        }
        self.spent += cost;
        if let Some(group) = group {
            self.groups[group].1 = used;
            self.groups[group].2.push(&share.encoded);
        } else {
            // Room for all at once: growing step by step makes the threads of a round wait for each other's memory.
            let mut entities = Vec::with_capacity(self.fits + 1);
            entities.push(&share.encoded);
            self.groups.push((share.tick, used, entities));
        }
        true
    }
}

/// The bytes of a datagram that are not entities, at most: 3 around the state, 9 of tick, 6 of input, 6 of shot and
/// 9 of `placed`.
const AROUND_ENTITIES: usize = 33;

impl Round {
    /// Hands to `send` the datagrams for the player of `entity`: its own entity first, then the nearest ones, as long
    /// as they and their headers of `header` bytes fit in `budget` bytes. When not all fit, those around take turns.
    #[expect(clippy::too_many_arguments, reason = "all of one player")]
    pub(crate) fn datagrams(
        &self,
        heard: &Heards,
        entity: EntityId,
        connection: ConnectionId,
        budget: usize,
        header: usize,
        turns: &mut Turns,
        space: &mut Space,
        mut send: impl FnMut(&[u8]),
    ) {
        // A player with no entity still has to learn the tick: the zone ignores input from before it last loaded.
        let Some(own) = heard.own(entity) else {
            encode_state(self.newest, None, ShotNumber(0), None, [], send);
            return;
        };
        // The zone of the player died. A newer tick would make the player disappear from its own screen, so the world
        // stands still there until another server has the zone.
        if is_silent(&heard.zones, own.from, self.newest) {
            return;
        }
        let controlled = own.entity.controlled;
        let own_connection = controlled.filter(|by| by.connection == connection);
        let applied = own_connection.map(|by| by.sequence);
        let placed = own_connection.and_then(|by| by.placed);
        // Shots keep their numbers from one connection to the next.
        let shot = controlled.map_or(ShotNumber(0), |by| by.shot);
        let position = own.entity.state.position;
        let usual = usize::try_from(BURST).unwrap_or(budget);
        let room = turns.room(budget, usual, self.typical_size);
        let near =
            self.nearby
                .nearest([position.x, position.y], SIGHT, room.most, &mut space.found);
        let own = Share::new(&own.entity.state, own.tick);
        let mut parcel = Parcel::new(budget, header, room.fits);
        parcel.add(&own);
        turns.take(
            self.newest,
            near,
            &self.ids,
            room,
            &mut space.desk,
            // Its own entity counts as sent: it is.
            |slot| self.ids[slot] == entity || parcel.add(&self.shares[slot]),
        );

        // The player's own entity is in the first group.
        for (n, (tick, _, entities)) in parcel.groups.into_iter().enumerate() {
            let applied = applied.filter(|_| n == 0);
            let shot = if n == 0 { shot } else { ShotNumber(0) };
            let placed = placed.filter(|_| n == 0);
            encode_state(tick, applied, shot, placed, entities, &mut send);
        }
    }
}
