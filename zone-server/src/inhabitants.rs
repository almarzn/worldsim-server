//! The characters of a zone: where they appear, and what they do in a tick.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use worldsim_core::{
    Character, Description, EntityId, EntityState, Errand, Go, Lean, Order, Places as Points,
    Sense, StanceId, TICKS_PER_SECOND, Tick, Universe, Vec3, Word,
};

use crate::{
    Area, Body, Passer, World,
    ground::CEDES_FOR,
    harm::Life,
    notice::Noteworthy,
    places::{self, Places},
    random::Random,
    room::{Asks, Room, Verdict},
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
/// How far characters appear, in meters: from a player, or from the start with no player.
const SPAWN_RADIUS: f32 = 150.0;
/// How often a place is picked for one character before it is left out.
const PLACE_TRIES: usize = 16;
/// The same in one tick for one that is gone. A later tick tries again.
const RETURN_TRIES: usize = 4;
/// How fast one makes way, in meters per second, if it was not faster already.
const LEAVES_AT: f32 = 1.4;
/// Ticks between two counts of who is where: 1 s. In that time, each character is judged once.
const COUNT_EVERY: u64 = TICKS_PER_SECOND;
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
    /// The universe made it from this.
    seed: u64,
    life: Life,
    mind: Box<dyn Character>,
    order: Order,
    pose: Pose,
    steering: Steering,
    /// Whether something happened that it must think about before its turn.
    startled: bool,
    presence: Presence,
}

/// Whether the players leave it room.
enum Presence {
    Here,
    /// It makes way for the players at these points.
    Leaving {
        players: Points,
        /// In ticks lived through.
        since: u64,
    },
    /// Its slot waits for another one.
    Gone,
}

impl Resident {
    /// The `seed` gives it its mind and its ways.
    fn new(universe: &dyn Universe, id: u64, seed: u64, position: Vec3, heading: f32) -> Self {
        let born = Random::new(MIND, seed).next();
        Self {
            id: EntityId(id),
            seed: born,
            life: Life::FULL,
            mind: universe.character(born),
            order: Order {
                go: Go::Stay,
                speed: 0.0,
                stance: StanceId::default(),
                wary: false,
            },
            pose: Pose::new(position, heading),
            steering: Steering::new(Random::new(WAY, seed), position),
            startled: false,
            presence: Presence::Here,
        }
    }

    /// One that another zone had. It thinks at once.
    fn arrived(universe: &dyn Universe, id: EntityId, passer: &Passer, lived: u64) -> Self {
        let mut pose = Pose::new(passer.position, passer.heading);
        pose.velocity = passer.velocity;
        // Not the ways that it took when it was here before.
        let ways = Random::new(WAY, id.0 ^ lived.rotate_left(32));
        Self {
            id,
            seed: passer.seed,
            life: Life::Up(passer.health),
            mind: universe.resume(passer.seed, &passer.lived),
            order: Order {
                go: Go::Stay,
                speed: 0.0,
                stance: passer.stance,
                wary: false,
            },
            pose,
            steering: Steering::new(ways, passer.position),
            startled: true,
            presence: Presence::Here,
        }
    }

    fn is_here(&self) -> bool {
        !matches!(self.presence, Presence::Gone)
    }

    /// Whether it looks around and thinks in this tick. By their IDs, so that as many take their turn at each tick. One
    /// who searches for someone takes the short turn everywhere.
    fn is_turn(&self, lived: u64, near: &NearPlayers) -> bool {
        let every = if self.mind.seeks().is_some() {
            NEAR_TURN
        } else {
            near.turn(self.pose.position)
        };
        (lived + self.id.0).is_multiple_of(every)
    }

    /// The order that its body follows: to make way comes before a stroll, and after a fright.
    fn wants(&self) -> Order {
        match self.presence {
            Presence::Leaving { players, .. } if !self.order.wary => Order {
                go: Go::AwayFrom(players),
                speed: self.order.speed.max(LEAVES_AT),
                ..self.order
            },
            Presence::Here | Presence::Leaving { .. } | Presence::Gone => self.order,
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
            lean: Lean::default(),
            aboard: None,
        }
    }
}

pub(crate) struct Inhabitants {
    pub(crate) universe: Box<dyn Universe>,
    residents: Vec<Resident>,
    /// How many this zone makes. Those that come from its neighbors are on top.
    own: usize,
    /// Where this zone makes them.
    suits: Suits,
    /// With no player to be near to, the next ones appear around this place.
    start: Vec3,
    /// Since a new map, others may still come from the zones around, or go there. Until then, in ticks lived through,
    /// nobody comes on top nor goes for being one too many.
    settles: u64,
    /// The slot of each one: its index in `residents`.
    slots: BTreeMap<EntityId, usize>,
    /// Those that wait to search for a way, first come first served.
    queue: VecDeque<usize>,
    /// Those that are out, the longest first.
    down: VecDeque<usize>,
    /// The slots of those that are gone, the longest first, and since when, in ticks lived through.
    gone: VecDeque<(usize, u64)>,
    /// With none, the characters are as many however many players there are.
    room: Option<Room>,
    /// Characters appear where they can walk to it. `None` if there is no such place.
    anchor: Option<Vec3>,
    /// Where the next ones appear, and the number of the next one.
    spots: Random,
    next: u64,
    /// The ID of its first character.
    first: u64,
    /// Ticks lived through. The numbers of the ticks skip some when the server is late, so they
    /// cannot say whose turn it is to look, nor who has been stuck for a while.
    lived: u64,
    /// In the last tick, one character after another, and in the order in which each one said it.
    said: Vec<Said>,
}

type Suits = Box<dyn Fn(Vec3) -> bool + Send>;

/// Near the start, and from where one can walk to where entities appear.
fn anchor(world: &World, body: Body, start: Vec3) -> Option<Vec3> {
    let mut nobody = places::Taken::new(body, std::iter::empty());
    Places::new(body, start).free(world, body, &mut nobody)
}

/// A place picked at random around `middle`, that `suits`, where the body fits and which can be walked to from `anchor`.
fn place(
    world: &World,
    body: Body,
    anchor: Vec3,
    middle: Vec3,
    suits: impl FnOnce(Vec3) -> bool,
    random: &mut Random,
) -> Option<Vec3> {
    // The root spreads them evenly over the disk.
    let far = SPAWN_RADIUS * random.share().sqrt();
    let (sin, cos) = random.between(0.0, std::f32::consts::TAU).sin_cos();
    let spot = Vec3::new(middle.x + far * cos, middle.y + far * sin, middle.z);
    let spot = on_surface(world, spot, 50.0)?;
    let spot = body.fits(world.collisions.as_ref(), spot)?;
    if !suits(spot) {
        return None;
    }
    let end = world.paths.end(anchor, spot).ok()?;
    ((end.x - spot.x).hypot(end.y - spot.y) <= 2.0 * body.radius()).then_some(spot)
}

impl Inhabitants {
    pub(crate) fn new(
        universe: Box<dyn Universe>,
        (first, count): (u64, usize),
        suits: Suits,
        world: &World,
        body: Body,
    ) -> Self {
        let mut residents: Vec<Resident> = Vec::new();
        let start = world.start;
        let anchor = anchor(world, body, start);
        if let Some(anchor) = anchor {
            for index in 0..count as u64 {
                let mut random = Random::new(PLACE, index);
                let Some(position) = (0..PLACE_TRIES)
                    .find_map(|_| place(world, body, anchor, start, &suits, &mut random))
                else {
                    continue;
                };
                let heading = random.between(-std::f32::consts::PI, std::f32::consts::PI);
                let number = residents.len() as u64;
                residents.push(Resident::new(
                    universe.as_ref(),
                    first + number,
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
            own: residents.len(),
            residents,
            suits,
            start,
            settles: 0,
            slots,
            queue: VecDeque::new(),
            down: VecDeque::new(),
            gone: VecDeque::new(),
            room: None,
            anchor,
            spots: Random::new(NEW_PLACE, 0),
            // Past every number that has served, so that no ID nor seed comes twice.
            next: count as u64,
            first,
            lived: 0,
            said: Vec::new(),
        }
    }

    /// The zone has another area from now on, with as many characters as it says.
    pub(crate) fn redraw(&mut self, world: &World, body: Body, area: Area) {
        self.suits = area.owns;
        self.own = area.characters;
        self.settles = self.lived + CEDES_FOR;
        match area.start {
            None => self.own = 0,
            Some(start) if start != self.start || self.anchor.is_none() => {
                self.start = start;
                self.anchor = anchor(world, body, start);
            }
            Some(_) => {}
        }
    }

    pub(crate) fn set_room(&mut self, most: usize) {
        self.room = Some(Room::new(most));
    }

    /// Whether it is here, up or not.
    pub(crate) fn has(&self, character: EntityId) -> bool {
        self.slots.contains_key(&character)
    }

    /// Whether it is here, and up.
    pub(crate) fn lives_here(&self, character: EntityId) -> bool {
        self.slots
            .get(&character)
            .is_some_and(|&slot| self.residents[slot].life.is_up())
    }

    pub(crate) fn let_go(&mut self, id: EntityId, now: Tick) -> Option<Passer> {
        let slot = *self.slots.get(&id)?;
        let resident = &self.residents[slot];
        let Life::Up(health) = resident.life else {
            return None;
        };
        let passer = Passer {
            seed: resident.seed,
            lived: resident.mind.save(now),
            position: resident.pose.position,
            velocity: resident.pose.velocity,
            heading: resident.pose.heading,
            stance: resident.order.stance,
            health,
            taken: crate::Taken::default(),
            errands: crate::Errands::default(),
        };
        self.leave(slot);
        Some(passer)
    }

    pub(crate) fn take_in(&mut self, id: EntityId, passer: &Passer) {
        let newcomer = Resident::arrived(self.universe.as_ref(), id, passer, self.lived);
        if let Some(room) = &mut self.room {
            room.add(passer.position);
        }
        let slot = match (self.slots.get(&id), self.gone.pop_front()) {
            (Some(&slot), gone) => {
                self.gone.extend(gone);
                slot
            }
            (None, Some((slot, _))) => slot,
            (None, None) => self.residents.len(),
        };
        self.move_in(slot, newcomer);
    }

    /// Whether it was here or not.
    pub(crate) fn remove(&mut self, id: EntityId) {
        if let Some(&slot) = self.slots.get(&id) {
            self.down.retain(|&down| down != slot);
            self.leave(slot);
        }
    }

    /// Its slot waits for another one.
    fn leave(&mut self, slot: usize) {
        let resident = &mut self.residents[slot];
        resident.presence = Presence::Gone;
        self.slots.remove(&resident.id);
        self.gone.push_back((slot, self.lived));
    }

    pub(crate) fn ask(&mut self, now: Tick, character: EntityId, errand: &Errand) -> bool {
        self.resident(character)
            .is_some_and(|resident| resident.life.is_up() && resident.mind.ask(now, errand))
    }

    pub(crate) fn take_words(&mut self) -> Vec<Said> {
        std::mem::take(&mut self.said)
    }

    fn here(&self) -> impl Iterator<Item = &Resident> {
        self.residents.iter().filter(|resident| resident.is_here())
    }

    /// Without those that are gone.
    pub(crate) fn len(&self) -> usize {
        self.residents.len() - self.gone.len()
    }

    /// Those that are here, in the order of their slots, out or not.
    pub(crate) fn states(&self) -> impl Iterator<Item = EntityState> + '_ {
        self.here().map(Resident::state)
    }

    pub(crate) fn positions(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.here().map(|resident| resident.pose.position)
    }

    /// Where those that are up stand.
    pub(crate) fn bodies(&self) -> impl Iterator<Item = (EntityId, Vec3)> + '_ {
        self.here()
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

    /// Makes characters leave where players are many, and where there are none while others are elsewhere. `seen` is as in `act`.
    pub(crate) fn make_way(&mut self, world: &World, body: Body, seen: &[EntityState]) {
        let Some(room) = &mut self.room else {
            return;
        };
        room.see(seen.iter().filter(|state| state.id.0 < FIRST_CHARACTER));
        if self.lived % COUNT_EVERY == 1 {
            let staying = self
                .residents
                .iter()
                .filter(|resident| matches!(resident.presence, Presence::Here))
                .map(|resident| resident.pose.position);
            room.count(staying);
        }
        let mut extra = if self.lived < self.settles {
            0
        } else {
            (self.residents.len() - self.gone.len()).saturating_sub(self.own)
        };
        for (slot, resident) in self.residents.iter_mut().enumerate() {
            let turn = (self.lived + slot as u64).is_multiple_of(COUNT_EVERY);
            // Whoever is out lies there until its time has come.
            if !turn || !resident.is_here() || !resident.life.is_up() {
                continue;
            }
            // A new one would only have to come again.
            if resident.mind.seeks().is_some() {
                resident.presence = Presence::Here;
                continue;
            }
            let useless = extra > 0 && room.is_empty();
            if useless || room.is_out_of_reach(resident.pose.position) {
                extra = extra.saturating_sub(1);
                resident.presence = Presence::Gone;
                self.slots.remove(&resident.id);
                self.gone.push_back((slot, self.lived));
                continue;
            }
            let since = match resident.presence {
                Presence::Leaving { since, .. } => Some(since),
                Presence::Here | Presence::Gone => None,
            };
            let asks = Asks {
                at: resident.pose.position,
                leaving: since.map(|since| self.lived - since),
                lingers: slot as u64 / COUNT_EVERY % 10,
                busy: resident.order.wary,
            };
            match room.judge(world.collisions.as_ref(), body, &asks) {
                Verdict::Stays => resident.presence = Presence::Here,
                Verdict::Leaves(players) => {
                    let since = since.unwrap_or(self.lived);
                    resident.presence = Presence::Leaving { players, since };
                }
                Verdict::Disappears => {
                    resident.presence = Presence::Gone;
                    self.slots.remove(&resident.id);
                    self.gone.push_back((slot, self.lived));
                }
            }
        }
    }

    /// Gives a slot to a new character: of the one that has been out the longest, if its time has come, or else of the
    /// one that has been gone the longest, if there is room. One at most, since to find a place takes time.
    pub(crate) fn replace(&mut self, world: &World, body: Body, now: Tick) {
        let Some(anchor) = self.anchor else {
            return;
        };
        if let Some(&slot) = self.down.front()
            && let Life::Out { since } = self.residents[slot].life
            && now.0 - since.0 >= REPLACED_AFTER
        {
            let extra = self.len() > self.own;
            let spot = (!extra)
                .then(|| self.spot(world, body, anchor, PLACE_TRIES, 0))
                .flatten();
            if let Some(position) = spot {
                self.down.pop_front();
                self.settle(slot, position);
            } else if extra || self.room.is_some() {
                // The body goes all the same, and another one comes once there is room.
                self.down.pop_front();
                self.leave(slot);
            }
        } else if self.len() < self.own
            && self.lived >= self.settles
            // Its area may have grown, and then no slot waits.
            && let (slot, since) = (self.gone.front().copied())
                .unwrap_or((self.residents.len(), self.settles))
            && let Some(position) = self.spot(world, body, anchor, RETURN_TRIES, self.lived - since)
        {
            self.gone.pop_front();
            self.settle(slot, position);
        }
    }

    /// Where a new character can appear. With none found, a later tick tries others.
    fn spot(
        &mut self,
        world: &World,
        body: Body,
        anchor: Vec3,
        tries: usize,
        waited: u64,
    ) -> Option<Vec3> {
        let room = self.room.as_ref();
        (0..tries).find_map(|_| {
            let middle = room
                .and_then(|room| room.someone(&mut self.spots))
                .unwrap_or(self.start);
            let suits = |spot| {
                (self.suits)(spot)
                    && room.is_none_or(|room| {
                        room.welcomes(world.collisions.as_ref(), body, spot, waited)
                    })
            };
            place(world, body, anchor, middle, suits, &mut self.spots)
        })
    }

    fn settle(&mut self, slot: usize, position: Vec3) {
        if let Some(room) = &mut self.room {
            room.add(position);
        }
        let heading = self
            .spots
            .between(-std::f32::consts::PI, std::f32::consts::PI);
        let number = self.next;
        self.next += 1;
        let newcomer = Resident::new(
            self.universe.as_ref(),
            self.first + number,
            number,
            position,
            heading,
        );
        self.move_in(slot, newcomer);
    }

    /// Into a slot, or into a new one after the others.
    fn move_in(&mut self, slot: usize, newcomer: Resident) {
        self.queue.retain(|&waiting| waiting != slot);
        if let Some(resident) = self.residents.get_mut(slot) {
            self.slots.remove(&resident.id);
            self.slots.insert(newcomer.id, slot);
            *resident = newcomer;
        } else {
            self.slots.insert(newcomer.id, slot);
            self.residents.push(newcomer);
        }
    }

    /// Notices and thinks, for those whose turn it is, then steers. `seen` is every entity as it was at the end of the last tick.
    ///
    /// Returns where each one wants to go in this tick, to be walked with everyone else.
    pub(crate) fn act(
        &mut self,
        world: &World,
        body: Body,
        now: Tick,
        seen: &[EntityState],
    ) -> impl Iterator<Item = (&mut Pose, (f32, f32))> {
        let near = NearPlayers::new(seen);
        self.lived += 1;
        let noteworthy = Noteworthy::new(self.universe.as_ref(), seen, &self.sought(&near));
        // What nobody took does not pile up.
        self.said.clear();
        for (number, resident) in self.residents.iter_mut().enumerate() {
            if !resident.is_here() || !resident.life.is_up() {
                continue;
            }
            let own = resident.state();
            let turn = resident.is_turn(self.lived, &near);
            if turn {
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
            // Whoever is hit reacts at once.
            if std::mem::take(&mut resident.startled) || turn {
                resident.order = resident.mind.think(now, &own);
                let words = std::iter::from_fn(|| resident.mind.tell());
                self.said.extend(words.map(|word| Said {
                    character: own.id,
                    position: own.position,
                    word,
                }));
            }
            let order = resident.wants();
            let due = resident
                .steering
                .heed(self.lived, &resident.pose, &order, body);
            if due && !resident.steering.waits {
                resident.steering.waits = true;
                self.queue.push_back(number);
            }
        }
        self.search(world);
        self.residents
            .iter_mut()
            .filter(|resident| resident.is_here() && resident.life.is_up())
            .map(move |resident| {
                let order = resident.wants();
                let stride = resident.steering.stride(&mut resident.pose, &order, body);
                (&mut resident.pose, stride)
            })
    }

    /// Whom those who look around in this tick seek, in order.
    fn sought(&self, near: &NearPlayers) -> Vec<Description> {
        let mut sought: Vec<Description> = self
            .residents
            .iter()
            .filter(|resident| resident.is_here() && resident.life.is_up())
            .filter_map(|resident| Some((resident, resident.mind.seeks()?)))
            .filter(|(resident, _)| resident.is_turn(self.lived, near))
            .map(|(_, whom)| whom)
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
            if !resident.is_here() || !resident.life.is_up() {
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
