//! One round: what each player gets of the states that came since the round before.

use std::collections::{BTreeMap, BTreeSet};

use worldsim_core::{EntityId, EntityState, Tick};
use worldsim_network::{ConnectionId, MAX_DATAGRAM, Sequence, ToClient, ZoneEntity};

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
    pub(crate) fn hear(&mut self, tick: Tick, states: Vec<ZoneEntity>) {
        if tick.0 + LATE < self.newest.0 {
            return;
        }
        if tick > self.newest {
            self.newest = tick;
            self.ticked = true;
        }
        for entity in states {
            let id = entity.state.id;
            if self
                .entities
                .get(&id)
                .is_some_and(|heard| heard.tick >= tick)
            {
                continue;
            }
            self.entities.insert(
                id,
                Heard {
                    entity,
                    tick,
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
        for id in std::mem::take(&mut self.fresh) {
            let Some(heard) = self.entities.get_mut(&id) else {
                continue;
            };
            heard.fresh = false;
            points.push(point(&heard.entity.state, shares.len()));
            shares.push(Share::new(heard.entity.state, heard.tick));
        }
        let total: usize = shares.iter().map(|share| share.size).sum();
        Round {
            newest,
            // At least 1, so that it can divide.
            typical_size: (total / shares.len().max(1)).max(1),
            nearby: Nearby::build(points),
            shares,
        }
    }

    /// Whether the zone has had input from a connection later than this one, which may be through another gateway.
    pub(crate) fn later_than(&self, id: EntityId, connection: ConnectionId) -> bool {
        self.own(id)
            .and_then(|heard| heard.entity.controlled)
            .is_some_and(|(of, _)| of > connection)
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
        id: state.id.0,
        slot: slot as u32,
    }
}

#[derive(Clone, Copy)]
struct Share {
    state: EntityState,
    tick: Tick,
    /// Bytes that it adds to a datagram.
    size: usize,
}

impl Share {
    fn new(state: EntityState, tick: Tick) -> Self {
        let size = length(tick, None, vec![state]) - length(tick, None, Vec::new());
        Self { state, tick, size }
    }
}

fn length(tick: Tick, applied: Option<Sequence>, entities: Vec<EntityState>) -> usize {
    ToClient::State {
        tick,
        applied,
        entities,
    }
    .encode()
    .iter()
    .map(Vec::len)
    .sum()
}

pub(crate) struct Round {
    newest: Tick,
    shares: Vec<Share>,
    nearby: Nearby,
    typical_size: usize,
}

/// The bytes of a datagram that are not entities, at most.
const AROUND_ENTITIES: usize = 24;

impl Round {
    /// The datagrams for the player of `entity`: its own entity first, then the nearest ones, as long as they and
    /// their headers of `header` bytes fit in `budget` bytes.
    pub(crate) fn datagrams(
        &self,
        heard: &Heards,
        entity: EntityId,
        connection: ConnectionId,
        budget: usize,
        header: usize,
        found: &mut Vec<Found>,
    ) -> Vec<Vec<u8>> {
        // A player with no entity still has to learn the tick: the zone ignores input from before it last loaded.
        let Some(own) = heard.own(entity) else {
            return ToClient::State {
                tick: self.newest,
                applied: None,
                entities: Vec::new(),
            }
            .encode();
        };
        let applied = own
            .entity
            .controlled
            .filter(|&(of, _)| of == connection)
            .map(|(_, sequence)| sequence);
        let position = own.entity.state.position;
        // One more than fits, and one for the player's own entity.
        let most = budget / self.typical_size + 2;
        self.nearby
            .nearest([position.x, position.y], SIGHT, most, found);

        let own = Share::new(own.entity.state, own.tick);
        let others = found
            .iter()
            .map(|one| &self.shares[one.slot as usize])
            .filter(|share| share.state.id != entity);
        // One group per tick, the player's own first. Almost always there is only one.
        let mut groups: Vec<(Tick, usize, Vec<EntityState>)> = Vec::new();
        let mut spent = 0;
        for share in std::iter::once(&own).chain(others) {
            let group = groups.iter().position(|(tick, ..)| *tick == share.tick);
            let filled = group.map_or(0, |group| groups[group].1);
            let room = MAX_DATAGRAM - AROUND_ENTITIES;
            let opens = filled == 0 || filled % room + share.size > room;
            let cost = share.size + if opens { header + AROUND_ENTITIES } else { 0 };
            if spent + cost > budget {
                break;
            }
            spent += cost;
            let group = group.unwrap_or_else(|| {
                groups.push((share.tick, 0, Vec::new()));
                groups.len() - 1
            });
            let (_, filled, entities) = &mut groups[group];
            // The next datagram starts empty.
            if opens {
                *filled = filled.next_multiple_of(room);
            }
            *filled += share.size;
            entities.push(share.state);
        }

        groups
            .into_iter()
            .flat_map(|(tick, _, entities)| {
                let has_own = entities.first().is_some_and(|first| first.id == entity);
                ToClient::State {
                    tick,
                    applied: applied.filter(|_| has_own),
                    entities,
                }
                .encode()
            })
            .collect()
    }
}
