//! The characters of a zone: where they appear, and what they do in a tick.

use std::collections::{BTreeMap, VecDeque};

use worldsim_core::{
    Character, Description, EntityId, EntityState, Errand, Go, Order, Sense, StanceId,
    TICKS_PER_SECOND, Tick, Universe, Vec3, Word,
};

use crate::{
    Body, World,
    harm::Life,
    notice::{LOOK_EVERY, Noteworthy},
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

/// One thing that a character said.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Said {
    pub character: EntityId,
    /// Where it was when it said it.
    pub position: Vec3,
    pub word: Word,
}

struct Resident {
    id: EntityId,
    life: Life,
    mind: Box<dyn Character>,
    order: Order,
    pose: Pose,
    steering: Steering,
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
    /// In the last tick, one character after another, and in the order in which each one said it.
    said: Vec<Said>,
}

/// Whether a character looks around in this tick. By their IDs, so that as many look at each one.
fn looks(lived: u64, character: EntityId) -> bool {
    (lived + character.0).is_multiple_of(LOOK_EVERY)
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
            said: Vec::new(),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.residents.len()
    }

    /// Whether it is here, and up.
    pub(crate) fn lives_here(&self, character: EntityId) -> bool {
        self.slots
            .get(&character)
            .is_some_and(|&slot| self.residents[slot].life.is_up())
    }

    pub(crate) fn ask(&mut self, now: Tick, character: EntityId, errand: &Errand) -> bool {
        self.resident(character)
            .is_some_and(|resident| resident.life.is_up() && resident.mind.ask(now, errand))
    }

    pub(crate) fn take_words(&mut self) -> Vec<Said> {
        std::mem::take(&mut self.said)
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
        self.lived += 1;
        let noteworthy = Noteworthy::new(self.universe.as_ref(), seen, &self.sought());
        // What nobody took does not pile up.
        self.said.clear();
        for (number, resident) in self.residents.iter_mut().enumerate() {
            if !resident.life.is_up() {
                continue;
            }
            let own = resident.state();
            if looks(self.lived, own.id) {
                let wary = resident.order.wary;
                noteworthy.look(
                    world.collisions.as_ref(),
                    body,
                    &own,
                    wary,
                    resident.mind.seeks(),
                    |other, sense| {
                        resident.mind.notice(now, &own, other, sense);
                    },
                );
            }
            resident.order = resident.mind.think(now, &own);
            let words = std::iter::from_fn(|| resident.mind.tell());
            self.said.extend(words.map(|word| Said {
                character: own.id,
                position: own.position,
                word,
            }));
            let due = resident
                .steering
                .heed(self.lived, own.position, &resident.order, body);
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

    /// Whom those who look around in this tick seek, in order.
    fn sought(&self) -> Vec<Description> {
        let mut sought: Vec<Description> = self
            .residents
            .iter()
            .filter(|resident| resident.life.is_up() && looks(self.lived, resident.id))
            .filter_map(|resident| resident.mind.seeks())
            .collect();
        sought.sort_unstable();
        sought.dedup();
        sought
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
