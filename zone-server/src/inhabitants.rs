//! The characters of a zone: where they appear, and what they do in a tick.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use worldsim_core::{
    Character, EntityId, EntityState, Go, Order, Sense, StanceId, TICKS_PER_SECOND, Tick, Universe,
    Vec3,
};

use crate::{
    Body, World,
    harm::Life,
    notice::Noteworthy,
    places::{Places, Taken},
    random::Random,
    simulation::Pose,
    steer::{Steering, on_surface},
};

/// The first ID of a character, and the others follow. No player can have these, so that none can
/// take a character. JavaScript holds them exactly, as it does whole numbers up to `1 << 53`.
pub const FIRST_CHARACTER: u64 = 1 << 52;
/// The most searches for a way in one tick, at about 0.1 ms each. The others wait their turn.
pub const SEARCHES_PER_TICK: usize = 32;
/// Ticks from one turn of a character to its next, to look around and think: 5 turns per second near
/// a player.
const NEAR_TURN: u64 = TICKS_PER_SECOND / 5;
/// The same far from every player: two turns per second. This is half of [`Tree::LINGER`], after
/// which a condition that holds all along seems to start again. So a late server may skip every
/// other tick number.
///
/// [`Tree::LINGER`]: worldsim_core::ai::Tree::LINGER
const FAR_TURN: u64 = TICKS_PER_SECOND / 2;
/// Whoever is this close to a player is near, in meters. Up to about three times that may be too.
const NEAR: f32 = 100.0;
/// How far from the start characters appear, in meters.
const SPAWN_RADIUS: f32 = 150.0;
/// How often a place is picked for one character before it is left out.
const PLACE_TRIES: usize = 16;
/// Another character takes the place of one that is out after this long: 20 s.
const REPLACED_AFTER: u64 = 20 * TICKS_PER_SECOND;
/// What the random numbers are for.
const PLACE: u64 = 1 << 32;
const MIND: u64 = 2 << 32;
const WAY: u64 = 3 << 32;
const NEW_PLACE: u64 = 4 << 32;

/// The squares of the map, [`NEAR`] wide, that have a player in them or beside them.
struct NearPlayers(BTreeSet<(i32, i32)>);

impl NearPlayers {
    fn new(seen: &[EntityState]) -> Self {
        let players: BTreeSet<_> = seen
            .iter()
            .filter(|state| state.id.0 < FIRST_CHARACTER)
            .map(|state| Self::square(state.position))
            .collect();
        let around = |(x, y)| (-1..=1).flat_map(move |i| (-1..=1).map(move |j| (x + i, y + j)));
        Self(players.into_iter().flat_map(around).collect())
    }

    fn square(at: Vec3) -> (i32, i32) {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a map is a few kilometers wide"
        )]
        let along = |value: f32| (value / NEAR).floor() as i32;
        (along(at.x), along(at.y))
    }

    fn turn(&self, at: Vec3) -> u64 {
        if self.0.contains(&Self::square(at)) {
            NEAR_TURN
        } else {
            FAR_TURN
        }
    }
}

struct Resident {
    id: EntityId,
    life: Life,
    mind: Box<dyn Character>,
    order: Order,
    pose: Pose,
    steering: Steering,
    /// Whether something happened that it must think about before its turn.
    startled: bool,
}

impl Resident {
    /// The `number` gives it its ID, and `seed` its mind and its ways.
    fn new(universe: &dyn Universe, number: u64, seed: u64, position: Vec3, heading: f32) -> Self {
        Self {
            id: EntityId(FIRST_CHARACTER + number),
            life: Life::FULL,
            mind: universe.character(Random::new(MIND, seed).next()),
            order: Order {
                go: Go::Stay,
                speed: 0.0,
                stance: StanceId::default(),
                wary: false,
            },
            pose: Pose::new(position, heading),
            steering: Steering::new(Random::new(WAY, seed), position),
            startled: false,
        }
    }

    fn state(&self) -> EntityState {
        EntityState {
            id: self.id,
            kind: self.mind.kind(),
            stance: if self.life.is_up() {
                self.order.stance
            } else {
                StanceId::default()
            },
            health: self.life.health(),
            position: self.pose.position,
            velocity: self.pose.velocity,
            heading: self.pose.heading,
        }
    }
}

pub(crate) struct Inhabitants {
    pub(crate) universe: Box<dyn Universe>,
    residents: Vec<Resident>,
    /// The slot of each one: its index in `residents`.
    slots: BTreeMap<EntityId, usize>,
    /// Those that wait to search for a way, first come first served.
    queue: VecDeque<usize>,
    /// Those that are out, the longest first.
    down: VecDeque<usize>,
    /// Characters appear where they can walk to it. `None` if there is no such place.
    anchor: Option<Vec3>,
    /// Where the next ones appear, and the number of the next one.
    spots: Random,
    next: u64,
    /// Ticks lived through. The numbers of the ticks skip some when the server is late, so they
    /// cannot say whose turn it is to look, nor who has been stuck for a while.
    lived: u64,
}

/// A place picked at random where the body fits, and from which `anchor` can be walked to.
fn place(world: &World, body: Body, anchor: Vec3, random: &mut Random) -> Option<Vec3> {
    // The root spreads them evenly over the disk.
    let far = SPAWN_RADIUS * random.share().sqrt();
    let (sin, cos) = random.between(0.0, std::f32::consts::TAU).sin_cos();
    let spot = Vec3::new(
        world.start.x + far * cos,
        world.start.y + far * sin,
        world.start.z,
    );
    let spot = on_surface(world, spot, 50.0)?;
    let spot = body.fits(world.collisions.as_ref(), spot)?;
    let end = *world.paths.path(anchor, spot).ok()?.last()?;
    ((end.x - spot.x).hypot(end.y - spot.y) <= 2.0 * body.radius()).then_some(spot)
}

impl Inhabitants {
    pub(crate) fn new(
        universe: Box<dyn Universe>,
        count: usize,
        world: &World,
        body: Body,
    ) -> Self {
        let mut residents: Vec<Resident> = Vec::new();
        // Near the start, and from where one can walk to where entities appear.
        let anchor = Places::new(body).free(world, body, &mut Taken::new(body, std::iter::empty()));
        if let Some(anchor) = anchor {
            for index in 0..count as u64 {
                let mut random = Random::new(PLACE, index);
                let Some(position) =
                    (0..PLACE_TRIES).find_map(|_| place(world, body, anchor, &mut random))
                else {
                    continue;
                };
                let heading = random.between(-std::f32::consts::PI, std::f32::consts::PI);
                let number = residents.len() as u64;
                residents.push(Resident::new(
                    universe.as_ref(),
                    number,
                    index,
                    position,
                    heading,
                ));
            }
        }
        let slots = residents
            .iter()
            .enumerate()
            .map(|(slot, resident)| (resident.id, slot))
            .collect();
        Self {
            universe,
            residents,
            slots,
            queue: VecDeque::new(),
            down: VecDeque::new(),
            anchor,
            spots: Random::new(NEW_PLACE, 0),
            // Past every number that has served, so that no ID nor seed comes twice.
            next: count as u64,
            lived: 0,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.residents.len()
    }

    /// Each one in its slot, out or not.
    pub(crate) fn states(&self) -> impl Iterator<Item = EntityState> + '_ {
        self.residents.iter().map(Resident::state)
    }

    pub(crate) fn positions(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.residents.iter().map(|resident| resident.pose.position)
    }

    /// Where those that are up stand.
    pub(crate) fn bodies(&self) -> impl Iterator<Item = (EntityId, Vec3)> + '_ {
        self.residents
            .iter()
            .filter(|resident| resident.life.is_up())
            .map(|resident| (resident.id, resident.pose.position))
    }

    fn resident(&mut self, id: EntityId) -> Option<&mut Resident> {
        self.residents.get_mut(*self.slots.get(&id)?)
    }

    /// Lowers the health of a character that is up, and says where it stands.
    pub(crate) fn hurt(&mut self, id: EntityId, harm: u8) -> Option<Vec3> {
        let resident = self.resident(id)?;
        resident.life.hurt(harm).then_some(resident.pose.position)
    }

    /// Puts a character with no health left out. Whether it is out.
    pub(crate) fn fall(&mut self, id: EntityId, now: Tick) -> bool {
        let Some(&slot) = self.slots.get(&id) else {
            return false;
        };
        let resident = &mut self.residents[slot];
        if resident.life.fall(now) {
            resident.pose.velocity = Vec3::default();
            self.down.push_back(slot);
        }
        !resident.life.is_up()
    }

    /// Tells each character of `pains` who has harmed it, before it thinks. `seen` is as in `act`: of one that is not
    /// there, nothing is known.
    pub(crate) fn feel(&mut self, now: Tick, pains: &[(EntityId, EntityId)], seen: &[EntityState]) {
        if pains.is_empty() {
            return;
        }
        let mut those: BTreeMap<EntityId, Option<EntityState>> =
            pains.iter().map(|&(_, by)| (by, None)).collect();
        for state in seen {
            if let Some(found) = those.get_mut(&state.id) {
                *found = Some(*state);
            }
        }
        for &(target, by) in pains {
            if let Some(Some(other)) = those.get(&by)
                && let Some(resident) = self.resident(target)
                && resident.life.is_up()
            {
                let own = resident.state();
                resident.mind.notice(now, &own, other, Sense::Pain);
                resident.startled = true;
            }
        }
    }

    /// Gives the slot of the one that has been out the longest to a new character, if its time has come. One at
    /// most, since to find a place takes time.
    pub(crate) fn replace(&mut self, world: &World, body: Body, now: Tick) {
        let (Some(&slot), Some(anchor)) = (self.down.front(), self.anchor) else {
            return;
        };
        let due = matches!(self.residents[slot].life,
            Life::Out { since } if now.0 - since.0 >= REPLACED_AFTER);
        if !due {
            return;
        }
        // With no place found, a later tick tries others.
        let spots = &mut self.spots;
        let Some(position) = (0..PLACE_TRIES).find_map(|_| place(world, body, anchor, spots))
        else {
            return;
        };
        let heading = spots.between(-std::f32::consts::PI, std::f32::consts::PI);
        let number = self.next;
        self.next += 1;
        let newcomer = Resident::new(self.universe.as_ref(), number, number, position, heading);
        self.down.pop_front();
        self.queue.retain(|&waiting| waiting != slot);
        self.slots.remove(&self.residents[slot].id);
        self.slots.insert(newcomer.id, slot);
        self.residents[slot] = newcomer;
    }

    /// Notices, thinks and steers. `seen` is every entity as it was at the end of the last tick.
    ///
    /// Returns where each one wants to go in this tick, to be walked with everyone else.
    pub(crate) fn act(
        &mut self,
        world: &World,
        body: Body,
        now: Tick,
        seen: &[EntityState],
    ) -> impl Iterator<Item = (&mut Pose, (f32, f32))> {
        let noteworthy = Noteworthy::new(self.universe.as_ref(), seen);
        let near = NearPlayers::new(seen);
        self.lived += 1;
        for (number, resident) in self.residents.iter_mut().enumerate() {
            if !resident.life.is_up() {
                continue;
            }
            let own = resident.state();
            // By their IDs, so that as many take their turn at each tick.
            let turn = (self.lived + own.id.0).is_multiple_of(near.turn(own.position));
            if turn {
                let wary = resident.order.wary;
                noteworthy.look(
                    world.collisions.as_ref(),
                    body,
                    &own,
                    wary,
                    |other, sense| {
                        resident.mind.notice(now, &own, other, sense);
                    },
                );
            }
            // Whoever is hit reacts at once.
            if std::mem::take(&mut resident.startled) || turn {
                resident.order = resident.mind.think(now, &own);
            }
            let due = resident
                .steering
                .heed(self.lived, &resident.pose, &resident.order, body);
            if due && !resident.steering.waits {
                resident.steering.waits = true;
                self.queue.push_back(number);
            }
        }
        self.search(world);
        self.residents
            .iter_mut()
            .filter(|resident| resident.life.is_up())
            .map(move |resident| {
                let stride = resident
                    .steering
                    .stride(&mut resident.pose, &resident.order, body);
                (&mut resident.pose, stride)
            })
    }

    fn search(&mut self, world: &World) {
        let mut searches = 0;
        while searches < SEARCHES_PER_TICK {
            let Some(number) = self.queue.pop_front() else {
                break;
            };
            let resident = &mut self.residents[number];
            resident.steering.waits = false;
            if !resident.life.is_up() {
                continue;
            }
            if let Some(again) = resident.steering.search(world, &resident.pose) {
                searches += 1;
                if again {
                    resident.steering.waits = true;
                    self.queue.push_back(number);
                }
            }
        }
    }
}
