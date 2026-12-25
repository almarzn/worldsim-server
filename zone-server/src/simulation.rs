//! The players, the characters and the rides of one zone, one tick at a time.

use std::{collections::BTreeMap, io, num::NonZeroUsize, sync::Arc};

use worldsim_core::{
    EntityId, EntityState, Health, KindId, StanceId, TICKS_PER_SECOND, Tick, Traffic, Universe,
    Vec3, Wish,
};
use worldsim_navigation::Lanes;

use crate::{
    Body, World,
    crew::{Crew, Move},
    inhabitants::{FIRST_CHARACTER, Inhabitants},
    places::{Places, Taken},
    traffic::{FIRST_RIDE, Following},
};

/// Without input for this long, an entity stops: 500 ms.
const STOPS_AFTER: u64 = TICKS_PER_SECOND / 2;
/// Without input for this long, it leaves: 10 s.
const LEAVES_AFTER: u64 = 10 * TICKS_PER_SECOND;
/// How long the zone remembers that an entity left: 60 s. No packet is that late.
const REMEMBERED: u64 = 60 * TICKS_PER_SECOND;

/// The most entities that appear in one tick.
const MOST_APPEARING: usize = 200;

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

/// The last input that moved a player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Controlled {
    pub connection: u64,
    pub sequence: u32,
}

/// An entity, and what controls it if it is a player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walker {
    pub state: EntityState,
    pub controlled: Option<Controlled>,
}

/// Where an entity stands, how it moves and where it looks.
pub(crate) struct Pose {
    pub(crate) position: Vec3,
    pub(crate) velocity: Vec3,
    pub(crate) heading: f32,
}

impl Pose {
    pub(crate) fn new(position: Vec3, heading: f32) -> Self {
        Self {
            position,
            velocity: Vec3::default(),
            heading,
        }
    }

    /// Looks the way of `east` and `north`, if that is a way.
    pub(crate) fn face(&mut self, east: f32, north: f32) {
        if east != 0.0 || north != 0.0 {
            self.heading = north.atan2(east);
        }
    }
}

struct Player {
    pose: Pose,
    wish: Wish,
    number: (u64, u32),
    heard: Tick,
}

/// An iterator that knows how many items are left, which a chain of two does not.
struct Counted<I> {
    items: I,
    left: usize,
}

impl<I: Iterator> Iterator for Counted<I> {
    type Item = I::Item;

    fn next(&mut self) -> Option<I::Item> {
        let item = self.items.next()?;
        self.left = self.left.saturating_sub(1);
        Some(item)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

impl<I: Iterator> ExactSizeIterator for Counted<I> {}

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
    turned_away: u64,
    inhabitants: Option<Inhabitants>,
    traffic: Option<Box<dyn Traffic>>,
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
            turned_away: 0,
            inhabitants: None,
            traffic: None,
        }
    }

    /// Makes `universe` say what the players are, and fills the world around its start with up to
    /// `characters` characters. One for which no place is found is left out.
    #[must_use]
    pub fn inhabited(mut self, universe: Box<dyn Universe>, characters: usize) -> Self {
        // Their IDs belong to the characters now.
        self.players.split_off(&EntityId(FIRST_CHARACTER));
        let inhabitants = Inhabitants::new(universe, characters, &self.world, self.body);
        self.inhabitants = Some(inhabitants);
        self
    }

    /// How many characters live here.
    pub fn characters(&self) -> usize {
        self.inhabitants.as_ref().map_or(0, Inhabitants::len)
    }

    /// Puts up to `rides` rides of the universe on `lanes`, driven by nobody, with [`Following`]. One for which no
    /// place is found is left out. Call it after [`Self::inhabited`], with 0 characters if nobody walks: without a
    /// universe there is nothing to ride, and the call does nothing.
    #[must_use]
    pub fn with_traffic(self, lanes: Lanes, rides: usize) -> Self {
        let Some(inhabitants) = &self.inhabitants else {
            return self;
        };
        let universe = inhabitants.universe.as_ref();
        let traffic = Following::new(universe, lanes, rides, self.world.start);
        self.driven_by(Box::new(traffic))
    }

    /// Takes the rides of `traffic`, whatever drives them: this is how a universe brings its own driving.
    #[must_use]
    pub fn driven_by(mut self, traffic: Box<dyn Traffic>) -> Self {
        // Their IDs belong to the rides now.
        self.players.split_off(&EntityId(FIRST_CHARACTER));
        self.traffic = Some(traffic);
        self
    }

    /// How many rides go along the lanes.
    pub fn rides(&self) -> usize {
        self.traffic
            .as_ref()
            .map_or(0, |traffic| traffic.states().len())
    }

    /// Walks everyone on this many threads, instead of one. The states stay the same.
    pub fn on_threads(self, threads: NonZeroUsize) -> io::Result<Self> {
        let crew = Crew::new(threads)?;
        Ok(Self { crew, ..self })
    }

    pub fn tick(&self) -> Tick {
        self.tick
    }

    /// The players, then the characters, then the rides, all in the order of their IDs.
    pub fn walkers(&self) -> impl ExactSizeIterator<Item = Walker> + '_ {
        let universe = self
            .inhabitants
            .as_ref()
            .map(|inhabitants| inhabitants.universe.as_ref());
        let players = self.players.iter().map(move |(&id, player)| Walker {
            state: EntityState {
                id,
                kind: universe.map_or_else(KindId::default, Universe::player),
                stance: universe.map_or_else(StanceId::default, |universe| {
                    universe.player_stance(player.wish.stance())
                }),
                health: Health::FULL,
                position: player.pose.position,
                velocity: player.pose.velocity,
                heading: player.pose.heading,
            },
            controlled: Some(Controlled {
                connection: player.number.0,
                sequence: player.number.1,
            }),
        });
        let characters = self
            .inhabitants
            .iter()
            .flat_map(Inhabitants::states)
            .map(|state| Walker {
                state,
                controlled: None,
            });
        let rides = self
            .traffic
            .iter()
            .flat_map(|traffic| (FIRST_RIDE..).zip(traffic.states()))
            .map(|(id, ride)| Walker {
                state: EntityState {
                    id: EntityId(id),
                    kind: ride.kind,
                    stance: StanceId::default(),
                    health: Health::FULL,
                    position: ride.position,
                    velocity: ride.velocity,
                    heading: ride.heading,
                },
                controlled: None,
            });
        Counted {
            items: players.chain(characters).chain(rides),
            left: self.players.len() + self.characters() + self.rides(),
        }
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
        // What the characters notice and the rides brake for: everyone as at the end of the last tick, which is also what
        // the players have been told.
        let seen: Vec<EntityState> = if self.inhabitants.is_some() || self.traffic.is_some() {
            self.walkers().map(|walker| walker.state).collect()
        } else {
            Vec::new()
        };
        // In the order of their first input.
        let mut new: Vec<Input> = Vec::new();
        let mut waiting: BTreeMap<EntityId, usize> = BTreeMap::new();
        for &input in inputs {
            if input.seen < self.loaded || self.belongs_to_the_zone(input.entity) {
                continue;
            }
            if let Some(player) = self.players.get_mut(&input.entity) {
                if input.number() > player.number {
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
        self.walk_all(&seen);
        if let Some(traffic) = &mut self.traffic {
            let on_foot = seen.iter().filter(|state| state.id.0 < FIRST_RIDE);
            let on_foot: Vec<Vec3> = on_foot.map(|state| state.position).collect();
            traffic.step(&on_foot);
        }
        // After the others have moved, so that nobody walks onto a newcomer in its first state.
        self.appear(&new);
    }

    fn remove_silent(&mut self) {
        let tick = self.tick;
        let left = &mut self.left;
        self.players.retain(|&id, player| {
            let silent = tick.0 - player.heard.0 >= LEAVES_AFTER;
            if silent {
                left.insert(id, tick);
            }
            !silent
        });
        left.retain(|_, &mut since| tick.0 - since.0 < REMEMBERED);
    }

    /// Whether the ID is one of a character or of a ride.
    fn belongs_to_the_zone(&self, entity: EntityId) -> bool {
        (self.inhabitants.is_some() || self.traffic.is_some()) && entity.0 >= FIRST_CHARACTER
    }

    /// Lets the characters decide, then walks them and the players.
    fn walk_all(&mut self, seen: &[EntityState]) {
        #[expect(clippy::cast_precision_loss, reason = "20 is exact")]
        let per_second = TICKS_PER_SECOND as f32;
        let stride = self.body.top_speed() / per_second;
        let mut walking: Vec<(&mut Pose, (f32, f32))> = self
            .players
            .values_mut()
            .map(|player| {
                if self.tick.0 - player.heard.0 >= STOPS_AFTER {
                    // It holds itself as before.
                    player.wish = Wish::STAY.with_stance(player.wish.stance());
                }
                let (east, north) = (player.wish.east(), player.wish.north());
                player.pose.face(east, north);
                (&mut player.pose, (east * stride, north * stride))
            })
            .collect();
        if let Some(inhabitants) = &mut self.inhabitants {
            walking.extend(inhabitants.act(&self.world, self.body, self.tick, seen));
        }
        // Neighbors walk one after the other, so that the world around them is still in the cache.
        // Nobody is in anybody's way, so the order changes nothing else.
        walking.sort_by_cached_key(|(pose, _)| neighborhood(pose.position));
        let moves = walking
            .iter()
            .map(|(pose, (east, north))| Move {
                from: pose.position,
                east: *east,
                north: *north,
            })
            .collect();
        let ends = self.crew.walk(&self.world, self.body, moves);
        for ((pose, _), end) in walking.into_iter().zip(ends) {
            let from = pose.position;
            pose.position = end;
            pose.velocity = Vec3::new(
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
        let standing = self
            .players
            .values()
            .map(|player| player.pose.position)
            .chain(self.inhabitants.iter().flat_map(Inhabitants::positions));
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

    /// Puts an entity at a place where its body is known to fit. Never one with the ID of a
    /// character or of a ride.
    pub fn enter(&mut self, input: &Input, position: Vec3) {
        if self.belongs_to_the_zone(input.entity) {
            return;
        }
        self.left.remove(&input.entity);
        self.players.insert(
            input.entity,
            Player {
                pose: Pose::new(position, 0.0),
                wish: input.wish,
                number: input.number(),
                heard: self.tick,
            },
        );
    }
}
