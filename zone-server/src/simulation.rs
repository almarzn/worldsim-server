//! The players of one zone, one tick at a time.

use std::{collections::BTreeMap, io, num::NonZeroUsize, sync::Arc};

use worldsim_core::{EntityId, EntityState, TICKS_PER_SECOND, Tick, Vec3, Wish};
use worldsim_snapshots::Saved;

use crate::{
    Body, World,
    crew::{Crew, Move},
    places::{Places, Taken},
};

/// Without input for this long, an entity stops: 500 ms.
const STOPS_AFTER: u64 = TICKS_PER_SECOND / 2;
/// Without input for this long, it leaves: 10 s.
const LEAVES_AFTER: u64 = 10 * TICKS_PER_SECOND;
/// How long the zone remembers that an entity left: 60 s. No packet is that late.
const REMEMBERED: u64 = 60 * TICKS_PER_SECOND;

/// The most entities that appear in one tick.
pub(crate) const MOST_APPEARING: usize = 200;

/// What a gateway passes on from a player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Input {
    pub entity: EntityId,
    /// Each new connection of an entity has a higher number.
    pub connection: u64,
    /// Of the packet, within its connection.
    pub sequence: u32,
    /// The tick on screen when the packet left.
    pub seen: Tick,
    pub wish: Wish,
}

impl Input {
    /// The order of packets: by connection, then by sequence.
    fn number(&self) -> (u64, u32) {
        (self.connection, self.sequence)
    }
}

/// An entity and the last input that moved it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walker {
    pub state: EntityState,
    pub connection: u64,
    pub sequence: u32,
}

struct Player {
    position: Vec3,
    velocity: Vec3,
    heading: f32,
    wish: Wish,
    number: (u64, u32),
    /// What its player sent before seeing this tick was aimed at the world before.
    since: Tick,
    heard: Tick,
}

impl Player {
    fn saved(&self) -> Saved {
        Saved {
            position: self.position,
            heading: self.heading,
        }
    }
}

/// The square of 16 m around a position, by row.
fn neighborhood(position: Vec3) -> (i32, i32) {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a map is a few kilometers wide"
    )]
    let along = |value: f32| (value / 16.0).floor() as i32;
    (along(position.y), along(position.x))
}

pub struct Simulation {
    world: Arc<World>,
    body: Body,
    crew: Crew,
    places: Places,
    /// The tick of the load: what was sent before it was aimed at another world.
    loaded: Tick,
    tick: Tick,
    players: BTreeMap<EntityId, Player>,
    /// The first tick without each of those that left. As after a load, they come back for an input sent after the
    /// player saw it, through any connection: a gateway whose clock is late may have given it a lower number.
    left: BTreeMap<EntityId, Tick>,
    /// Those that left in the last tick, as they were.
    departures: Vec<(EntityId, Saved)>,
    turned_away: u64,
}

impl Simulation {
    pub fn new(world: World, body: Body, loaded: Tick) -> Self {
        Self {
            world: Arc::new(world),
            body,
            crew: Crew::default(),
            places: Places::new(body),
            loaded,
            tick: loaded,
            players: BTreeMap::new(),
            left: BTreeMap::new(),
            departures: Vec::new(),
            turned_away: 0,
        }
    }

    /// Walks everyone on this many threads, instead of one. The states stay the same.
    pub fn on_threads(self, threads: NonZeroUsize) -> io::Result<Self> {
        let crew = Crew::new(threads)?;
        Ok(Self { crew, ..self })
    }

    pub fn tick(&self) -> Tick {
        self.tick
    }

    /// In the order of their IDs.
    pub fn walkers(&self) -> impl ExactSizeIterator<Item = Walker> + '_ {
        self.players.iter().map(|(&id, player)| Walker {
            state: EntityState {
                id,
                position: player.position,
                velocity: player.velocity,
                heading: player.heading,
            },
            connection: player.number.0,
            sequence: player.number.1,
        })
    }

    /// How many times an entity could not appear because every place was taken.
    pub fn turned_away(&self) -> u64 {
        self.turned_away
    }

    /// Applies `inputs` in order, then moves everyone by one tick. The new tick is `now`, or the
    /// one after the last if `now` is not later.
    pub fn step(&mut self, now: Tick, inputs: &[Input]) {
        self.tick = now.max(Tick(self.tick.0 + 1));
        let tick = self.tick;
        // In the order of their first input.
        let mut new: Vec<Input> = Vec::new();
        let mut waiting: BTreeMap<EntityId, usize> = BTreeMap::new();
        for &input in inputs {
            if input.seen < self.loaded {
                continue;
            }
            if let Some(player) = self.players.get_mut(&input.entity) {
                if input.number() > player.number && input.seen >= player.since {
                    player.number = input.number();
                    player.wish = input.wish;
                    player.heard = tick;
                }
            } else if let Some(&at) = waiting.get(&input.entity) {
                if input.number() > new[at].number() {
                    new[at] = input;
                }
            } else if self
                .left
                .get(&input.entity)
                .is_none_or(|&since| input.seen >= since)
            {
                waiting.insert(input.entity, new.len());
                new.push(input);
            }
        }
        self.remove_silent();
        self.walk_all();
        // After the others have moved, so that nobody walks onto a newcomer in its first state.
        self.appear(&new);
    }

    fn remove_silent(&mut self) {
        let tick = self.tick;
        let left = &mut self.left;
        let departures = &mut self.departures;
        departures.clear();
        self.players.retain(|&id, player| {
            let silent = tick.0 - player.heard.0 >= LEAVES_AFTER;
            if silent {
                left.insert(id, tick);
                departures.push((id, player.saved()));
            }
            !silent
        });
        left.retain(|_, &mut since| tick.0 - since.0 < REMEMBERED);
    }

    fn walk_all(&mut self) {
        #[expect(clippy::cast_precision_loss, reason = "20 is exact")]
        let per_second = TICKS_PER_SECOND as f32;
        let stride = self.body.top_speed() / per_second;
        // Neighbors walk one after the other, so that the world around them is still in the cache.
        // Nobody is in anybody's way, so the order changes nothing else.
        let mut players: Vec<&mut Player> = self.players.values_mut().collect();
        players.sort_by_cached_key(|player| neighborhood(player.position));
        let moves = players
            .iter_mut()
            .map(|player| {
                if self.tick.0 - player.heard.0 >= STOPS_AFTER {
                    player.wish = Wish::STAY;
                }
                let (east, north) = (player.wish.east(), player.wish.north());
                if east != 0.0 || north != 0.0 {
                    player.heading = north.atan2(east);
                }
                Move {
                    from: player.position,
                    east: east * stride,
                    north: north * stride,
                }
            })
            .collect();
        let ends = self.crew.walk(&self.world, self.body, moves);
        for (player, end) in players.into_iter().zip(ends) {
            let from = player.position;
            player.position = end;
            player.velocity = Vec3::new(
                (end.x - from.x) * per_second,
                (end.y - from.y) * per_second,
                (end.z - from.z) * per_second,
            );
        }
    }

    fn appear(&mut self, new: &[Input]) {
        if new.is_empty() {
            return;
        }
        let standing = self.players.values().map(|player| player.position);
        let mut taken = Taken::new(self.body, standing);
        // The others come with their next inputs: a restart must not stall on all the players.
        for input in new.iter().take(MOST_APPEARING) {
            // An entity with no place stays out. Its next input asks again.
            let Some(position) = self.places.free(&self.world, self.body, &mut taken) else {
                self.turned_away += 1;
                continue;
            };
            taken.add(position);
            self.enter(input, position);
        }
    }

    /// Puts an entity at a place where its body is known to fit.
    pub fn enter(&mut self, input: &Input, position: Vec3) {
        let saved = Saved {
            position,
            heading: 0.0,
        };
        self.put(input.entity, saved, input.number(), input.wish);
    }

    fn put(&mut self, entity: EntityId, saved: Saved, number: (u64, u32), wish: Wish) {
        let since = self.left.remove(&entity).unwrap_or(self.loaded);
        self.players.insert(
            entity,
            Player {
                position: saved.position,
                velocity: Vec3::default(),
                heading: saved.heading,
                wish,
                number,
                since,
                heard: self.tick,
            },
        );
    }

    /// Whether this input is from a player who is not here and may come in.
    pub(crate) fn lacks(&self, input: &Input) -> bool {
        let since = self.left.get(&input.entity).unwrap_or(&self.loaded);
        input.seen >= *since && !self.has(input.entity)
    }

    pub(crate) fn has(&self, entity: EntityId) -> bool {
        self.players.contains_key(&entity)
    }

    pub(crate) fn saved(&self, entity: EntityId) -> Option<Saved> {
        self.players.get(&entity).map(Player::saved)
    }

    pub(crate) fn take_departures(&mut self) -> Vec<(EntityId, Saved)> {
        std::mem::take(&mut self.departures)
    }

    pub(crate) fn remove(&mut self, entity: EntityId) {
        if self.players.remove(&entity).is_some() {
            self.left.insert(entity, self.tick);
        }
    }

    /// Empties the world. From now on, only what a player sends after seeing the next tick counts.
    pub(crate) fn restart(&mut self, now: Tick) {
        // The next tick is the first one of the new world.
        self.tick = Tick(now.0.saturating_sub(1)).max(self.tick);
        self.loaded = Tick(self.tick.0 + 1);
        self.players.clear();
        self.left.clear();
        self.departures.clear();
    }

    /// Brings entities back where they were, or puts them near the start if they never were anywhere, or if the world
    /// has changed there. Each comes with the number of its last connection. Returns those that found no place.
    pub(crate) fn arrive(&mut self, arrivals: &[(EntityId, Option<Saved>, u64)]) -> Vec<EntityId> {
        let mut turned_away = Vec::new();
        let mut taken: Option<Taken> = None;
        for &(entity, saved, connection) in arrivals {
            let back = saved.and_then(|saved| {
                let position = self
                    .body
                    .fits(self.world.collisions.as_ref(), saved.position)?;
                Some(Saved { position, ..saved })
            });
            let place = back.or_else(|| {
                let taken = taken.get_or_insert_with(|| {
                    let standing = self.players.values().map(|player| player.position);
                    Taken::new(self.body, standing)
                });
                let position = self.places.free(&self.world, self.body, taken)?;
                Some(Saved {
                    position,
                    heading: 0.0,
                })
            });
            let Some(place) = place else {
                self.turned_away += 1;
                turned_away.push(entity);
                continue;
            };
            if let Some(taken) = &mut taken {
                taken.add(place.position);
            }
            self.put(entity, place, (connection, 0), Wish::STAY);
        }
        turned_away
    }
}
