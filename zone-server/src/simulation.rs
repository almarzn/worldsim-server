//! The players, the characters and the rides of one zone, one tick at a time.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    num::NonZeroUsize,
    sync::Arc,
};

use worldsim_core::{
    Board, Driving, EntityId, EntityState, Errand, Health, KindId, Motion, Obstacle, Ride,
    RideState, ShotNumber, Shots, StanceId, TICKS_PER_SECOND, Tick, Traffic, Universe, Vec3, Wish,
    ZoneId,
};
use worldsim_navigation::Lanes;

use crate::{
    Area, Blow, Body, Harm, Judge, Kernel, Passer, Push, Traveller, Wanted, World,
    contacts::{Abroad, Contacts},
    crash::{Boxes, Crashes, Placed, TICK, meet, share, steps},
    crew::{Crew, Move},
    harm::Life,
    inhabitants::{FIRST_CHARACTER, Inhabitants, Said},
    notice::eyes,
    others::Others,
    places::{Places, Taken},
    player::Player,
    random::Random,
    rides::{Drives, FIRST_PARKED, RideRecord, Rides},
    shots::{LOOKS_BACK, Past, Ray, Record, nearer},
    slides::Slides,
    traffic::{Alone, Cuts, FIRST_RIDE, Following, LetGo, OnLane, SharedTraffic, makes_sense},
};

/// Without input for this long, an entity stops: 500 ms.
pub(crate) const STOPS_AFTER: u64 = TICKS_PER_SECOND / 2;
/// Without input for this long, it leaves: 10 s.
pub(crate) const LEAVES_AFTER: u64 = 10 * TICKS_PER_SECOND;
/// How long the zone remembers that an entity left: 60 s. No packet is that late.
pub(crate) const REMEMBERED: u64 = 60 * TICKS_PER_SECOND;
/// A player that is out gets up after this long: 5 s.
const GETS_UP_AFTER: u64 = 5 * TICKS_PER_SECOND;

/// A ride still touches one that it harmed, if that one is not seen for less than this long: 1 s.
const UNSEEN_FOR: u64 = TICKS_PER_SECOND;

/// Whoever wants to get in a ride of another zone goes to that zone once this near its middle, in meters. That zone knows
/// how large it is, and decides.
const BESIDE: f32 = 8.0;

/// How many rides to have the universe make, to find one of a given kind.
const SEEDS_TRIED: u64 = 1000;
/// What the random numbers are for.
const KINDS: u64 = 8 << 32;

/// The most players that get up in one tick: to find each a place takes time.
const MOST_GETTING_UP: usize = 8;

/// How far apart the IDs of the characters of two servers start, and so those of their rides.
const IDS_PER_SERVER: u64 = 1 << 32;
/// After so many, the first IDs come again: that is what fits between two kinds of entities.
const SERVERS: u64 = 1 << 18;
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
    pub shots: Shots,
    /// Where the player wants to be. `None` changes nothing.
    pub board: Option<Board>,
    /// Where the player has driven that ride.
    pub motion: Option<Motion>,
}

impl Input {
    /// The order of packets: by connection, then by sequence.
    pub(crate) fn number(&self) -> (u64, u32) {
        (self.connection, self.sequence)
    }
}

/// What was last taken from a player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Controlled {
    pub connection: u64,
    pub sequence: u32,
    /// The last shot answered.
    pub shot: ShotNumber,
    /// The tick at which the zone last decided where the ride of the player is, if it drives one.
    pub placed: Option<Tick>,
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

/// One that appears in this tick.
enum Arrival<'a> {
    New(&'a Input),
    /// A player that was out, and where it lies.
    Up(EntityId, Vec3),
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

/// Whoever is up and not aboard a ride, and where.
fn on_foot<'a>(
    players: &'a BTreeMap<EntityId, Player>,
    parked: &'a Rides,
    inhabitants: Option<&'a Inhabitants>,
) -> impl Iterator<Item = (EntityId, Vec3)> + 'a {
    players
        .iter()
        .filter(|&(&id, player)| player.life.is_up() && parked.aboard(id).is_none())
        .map(|(&id, player)| (id, player.pose.position))
        .chain(inhabitants.into_iter().flat_map(Inhabitants::bodies))
}

/// What the traffic brakes for, all around a ride.
fn outline(ride: &Placed) -> impl Iterator<Item = Obstacle> + use<> {
    ride.outline().into_iter().map(|at| Obstacle {
        at,
        gives_way: false,
    })
}

/// A ride of this kind. Other zones only show the kind, and all of one kind have one size. A kind that the universe makes
/// less than once in some hundred rides may not be found.
fn ride_like(universe: &dyn Universe, kind: KindId) -> Option<Ride> {
    (0..SEEDS_TRIED)
        .filter_map(|number| universe.ride(Random::new(KINDS, number).next()))
        .find(|ride| ride.kind == kind)
        .filter(makes_sense)
}

/// A ride of the traffic, where everyone sees it.
fn shown(traffic: &dyn Traffic, slides: &Slides, number: usize) -> Placed {
    Placed {
        ride: *traffic.ride(number),
        state: *slides.shown(number, &traffic.states()[number]),
    }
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
    /// As they were, those that left in the last tick.
    just_left: Vec<(EntityId, Traveller)>,
    turned_away: u64,
    inhabitants: Option<Inhabitants>,
    traffic: Option<Box<dyn SharedTraffic>>,
    /// The rides of the traffic, in the same order.
    in_traffic: Vec<EntityId>,
    /// Those that a crash pushed off their lanes.
    slides: Slides,
    /// Those that stand until a player drives them.
    parked: Rides,
    /// What its characters and rides have more in their IDs than those of server 0.
    numbers: u64,
    crashes: Box<dyn Crashes>,
    /// Each driver and whoever its ride harmed and still touches, with the last tick of that: one that passes over someone
    /// hits once.
    run_over: BTreeMap<(EntityId, EntityId), Tick>,
    harms: Vec<Harm>,
    /// Who was harmed, and by whom, still to be told before the characters think.
    pains: Vec<(EntityId, EntityId)>,
    /// Where the bodies stood in the last ticks, for the shots that were aimed then.
    past: Past,
    others: Others,
    /// The blows of the last tick to those that are not here.
    away: Vec<Blow>,
    /// Those that came from elsewhere, for the next tick.
    coming: Vec<Blow>,
    contacts: Contacts,
    /// The pushes that came from elsewhere, for the next tick.
    pushes: Vec<Push>,
    /// A ride of each kind that other zones have shown. `None` if the universe makes none like it.
    kinds: BTreeMap<KindId, Option<Ride>>,
}

impl Kernel for Simulation {
    fn redraw(&mut self, area: Area) {
        if let Some(start) = area.start {
            self.places.move_to(start);
        }
        self.parked.redraw(area.owns(), self.tick);
        if let Some(traffic) = &mut self.traffic {
            traffic.redraw(area.owner.as_ref());
        }
        if let Some(inhabitants) = &mut self.inhabitants {
            inhabitants.redraw(&self.world, self.body, &area);
        }
    }

    fn step(&mut self, now: Tick, inputs: &[Input]) {
        Self::step(self, now, inputs);
    }

    fn tick(&self) -> Tick {
        Self::tick(self)
    }

    fn walkers(&self) -> impl ExactSizeIterator<Item = Walker> + '_ {
        Self::walkers(self)
    }

    fn universe(&self) -> Option<&dyn Universe> {
        Self::universe(self)
    }

    fn has_character(&self, character: EntityId) -> bool {
        Self::has_character(self, character)
    }

    fn ask(&mut self, character: EntityId, errand: &Errand) -> bool {
        Self::ask(self, character, errand)
    }

    fn take_words(&mut self) -> Vec<Said> {
        Self::take_words(self)
    }

    fn has_player(&self, player: EntityId) -> bool {
        self.players.contains_key(&player)
    }

    fn traveller(&self, player: EntityId) -> Option<Traveller> {
        self.players.get(&player).map(Player::traveller)
    }

    fn release(&mut self, player: EntityId) -> Option<(Traveller, Option<Drives>)> {
        let own = self.players.remove(&player)?;
        let ride = self.parked.aboard(player).map(|aboard| aboard.ride);
        let leaves = own.board != ride.map(Board::In);
        let mut drives = self.parked.leave(player, leaves, self.tick);
        if let Some(drives) = &mut drives {
            let touched = self
                .run_over
                .range((player, EntityId(0))..=(player, EntityId(u64::MAX)));
            drives.touches = touched.map(|(&(_, target), _)| target).collect();
            drives.met = self.contacts.leave(drives.id, self.tick);
        }
        Some((own.traveller(), drives))
    }

    fn admit(&mut self, id: EntityId, traveller: Traveller, drives: Option<Drives>) {
        self.left.remove(&id);
        self.past.add(id, self.others.take(id));
        let mut player = Player::from_traveller(traveller);
        if let Some(drives) = drives
            && let Some(inhabitants) = &self.inhabitants
            && self
                .parked
                .come(inhabitants.universe.as_ref(), id, &drives, self.tick)
        {
            player.board = Some(if drives.leaves {
                Board::OnFoot
            } else {
                Board::In(drives.id)
            });
            drop(self.others.take(drives.id));
            self.contacts.come(drives.id, &drives.met);
            let touched = drives
                .touches
                .iter()
                .map(|&target| ((id, target), self.tick));
            self.run_over.extend(touched);
        }
        self.players.insert(id, player);
    }

    fn let_go(&mut self, character: EntityId) -> Option<Passer> {
        self.inhabitants.as_mut()?.let_go(character, self.tick)
    }

    fn take_in(&mut self, character: EntityId, passer: Passer) {
        if let Some(inhabitants) = &mut self.inhabitants {
            self.past.add(character, self.others.take(character));
            inhabitants.take_in(character, &passer);
        }
    }

    fn has_in_traffic(&self, ride: EntityId) -> bool {
        (FIRST_RIDE..FIRST_PARKED).contains(&ride.0) && self.in_traffic.contains(&ride)
    }

    fn lane_zones(&self) -> Vec<ZoneId> {
        let traffic = self.traffic.as_ref();
        traffic.map_or_else(Vec::new, |traffic| traffic.zones())
    }

    fn unsettled_lanes(&self) -> Vec<ZoneId> {
        let traffic = self.traffic.as_ref();
        traffic.map_or_else(Vec::new, |traffic| traffic.unsettled())
    }

    fn settle_lanes(&mut self) {
        if let Some(traffic) = &mut self.traffic {
            traffic.settle();
        }
    }

    fn show_lanes(&self) -> Vec<(EntityId, OnLane)> {
        let traffic = self.traffic.as_ref();
        let rides = traffic.map_or_else(Vec::new, |traffic| traffic.show());
        let id = |(number, at): (usize, OnLane)| (self.in_traffic[number], at);
        rides.into_iter().map(id).collect()
    }

    fn behind_on_lane(&self, at: &OnLane) -> Option<ZoneId> {
        self.traffic.as_ref()?.behind(at)
    }

    fn owner_on_lane(&self, at: &OnLane) -> Option<ZoneId> {
        self.traffic.as_ref()?.owner(at)
    }

    fn see_lanes(&mut self, open: &BTreeSet<ZoneId>, mut rides: Vec<(EntityId, OnLane)>) {
        // Others still show those that have just come here.
        let own: BTreeSet<EntityId> = self.in_traffic.iter().copied().collect();
        rides.retain(|(id, _)| !own.contains(id));
        if let Some(traffic) = &mut self.traffic {
            traffic.see(open, rides.into_iter().map(|(_, at)| at).collect());
        }
    }

    fn leave_lanes(&mut self) -> Vec<(EntityId, LetGo)> {
        let Some(traffic) = &mut self.traffic else {
            return Vec::new();
        };
        let mut gone = traffic.let_go();
        for one in &mut gone {
            one.saved = worldsim_core::Record::default()
                .with(1, &one.saved)
                .with(2, &self.slides.save(one.number));
        }
        let numbers: Vec<usize> = gone.iter().map(|one| one.number).collect();
        self.slides.move_up(&numbers);
        let ids: Vec<EntityId> = numbers.iter().map(|&one| self.in_traffic[one]).collect();
        for &number in numbers.iter().rev() {
            self.in_traffic.remove(number);
        }
        ids.into_iter().zip(gone).collect()
    }

    fn take_ride_in(&mut self, ride: EntityId, saved: &worldsim_core::Record) {
        if let (Some(traffic), Some(inhabitants)) = (&mut self.traffic, &self.inhabitants)
            && let Some(on_lane) = saved.get(1)
            && traffic.take_in(inhabitants.universe.as_ref(), &on_lane)
        {
            if let Some(slide) = saved.get(2) {
                let number = self.in_traffic.len();
                self.slides.resume(traffic.as_mut(), number, &slide);
            }
            self.in_traffic.push(ride);
            drop(self.others.take(ride));
        }
    }

    fn used_rides(&self) -> Vec<EntityId> {
        self.parked.used()
    }

    fn ride(&self, ride: EntityId) -> Option<RideRecord> {
        self.parked.record(ride)
    }

    fn strays(&self) -> Vec<EntityId> {
        self.parked.strays()
    }

    fn part(&mut self, ride: EntityId) -> Option<RideRecord> {
        self.parked.part(ride)
    }

    fn stand(&mut self, ride: EntityId, record: &RideRecord, brings_place: bool) -> bool {
        let Some(inhabitants) = &self.inhabitants else {
            return false;
        };
        let universe = inhabitants.universe.as_ref();
        let stands = self
            .parked
            .stand(universe, ride, (record, brings_place), self.tick);
        if stands {
            drop(self.others.take(ride));
            self.contacts.loaded(ride, self.tick);
        }
        stands
    }

    fn remove(&mut self, entity: EntityId) {
        if self.players.remove(&entity).is_some() {
            self.parked.is_left(entity, self.tick);
        } else if let Some(inhabitants) = &mut self.inhabitants
            && inhabitants.has(entity)
        {
            inhabitants.remove(entity);
        } else {
            self.parked.remove(entity, self.tick);
            // The zone that has it knows what it met.
            drop(self.contacts.leave(entity, self.tick));
        }
    }

    fn wants(&self, id: EntityId) -> Option<Wanted> {
        let player = self.players.get(&id)?;
        let Some(Board::In(ride)) = player.board.filter(|_| player.life.is_up()) else {
            return None;
        };
        if ride.0 < FIRST_PARKED || self.parked.aboard(id).is_some() {
            return None;
        }
        let (there, wanted) = if self.parked.has(ride) {
            (self.parked.at(ride).state.position, Wanted::Here)
        } else {
            let state = self.others.get(ride)?;
            (state.position, Wanted::Elsewhere(ride))
        };
        let own = player.pose.position;
        let away = (there.x - own.x).hypot(there.y - own.y);
        (away <= BESIDE).then_some(wanted)
    }

    fn take_left(&mut self) -> Vec<(EntityId, Traveller)> {
        std::mem::take(&mut self.just_left)
    }

    fn show(&mut self, tick: Tick, others: &[EntityState]) {
        for &state in others {
            // A late picture of one that has come here since.
            let here =
                self.has(state.id) || self.parked.has(state.id) || self.has_in_traffic(state.id);
            if !here {
                self.others.show(tick, state);
            }
        }
    }

    fn take_blows(&mut self) -> Vec<Blow> {
        std::mem::take(&mut self.away)
    }

    fn hurt(&mut self, blow: Blow) {
        self.coming.push(blow);
    }

    fn take_pushes(&mut self) -> Vec<Push> {
        self.contacts.take_unsent()
    }

    fn push(&mut self, push: Push) -> bool {
        let here = self.parked.has(push.target);
        if here {
            self.pushes.push(push);
        }
        here
    }

    fn answered(&mut self, push: &Push, now: Tick) {
        self.contacts.hear(push, now);
    }
}

impl Simulation {
    pub fn new(world: World, body: Body, loaded: Tick) -> Self {
        Self {
            numbers: 0,
            places: Places::new(body, world.start),
            world: Arc::new(world),
            body,
            crew: Crew::default(),
            loaded,
            tick: loaded,
            players: BTreeMap::new(),
            left: BTreeMap::new(),
            just_left: Vec::new(),
            turned_away: 0,
            inhabitants: None,
            traffic: None,
            in_traffic: Vec::new(),
            slides: Slides::default(),
            parked: Rides::default(),
            crashes: Box::new(Boxes),
            run_over: BTreeMap::new(),
            harms: Vec::new(),
            pains: Vec::new(),
            past: Past::default(),
            others: Others::default(),
            away: Vec::new(),
            coming: Vec::new(),
            contacts: Contacts::default(),
            pushes: Vec::new(),
            kinds: BTreeMap::new(),
        }
    }

    /// Gives its characters and rides IDs of their own, if no other server has the same `number`. The IDs reach the slow
    /// modules, so the number must not be the one of a zone (rule 6). Call it before the calls that make them.
    #[must_use]
    pub fn numbered(mut self, number: u32) -> Self {
        self.numbers = u64::from(number) % SERVERS * IDS_PER_SERVER;
        self.parked.next = FIRST_PARKED + self.numbers;
        self
    }

    /// Makes `universe` say what the players are, and fills the world around its start with up to
    /// `characters` characters. One for which no place is found is left out.
    #[must_use]
    pub fn inhabited(self, universe: Box<dyn Universe>, characters: usize) -> Self {
        self.inhabited_where(universe, characters, |_| true)
    }

    /// The same, but characters only appear in the places that suit: those that this zone owns. Else it would make them
    /// for its neighbors without end.
    #[must_use]
    pub fn inhabited_where(
        mut self,
        universe: Box<dyn Universe>,
        characters: usize,
        suits: impl Fn(Vec3) -> bool + Send + Sync + 'static,
    ) -> Self {
        // Their IDs belong to the characters now.
        self.players.split_off(&EntityId(FIRST_CHARACTER));
        let first = FIRST_CHARACTER + self.numbers;
        let inhabitants = Inhabitants::new(
            universe,
            (first, characters),
            Arc::new(suits),
            &self.world,
            self.body,
        );
        self.inhabitants = Some(inhabitants);
        self
    }

    /// Makes characters leave where players are many, and come back once they are few. `most` is how many
    /// entities may share a square of 150 m, players first. Without this, the characters are always as many.
    #[must_use]
    pub fn with_room(mut self, most: usize) -> Self {
        if let Some(inhabitants) = &mut self.inhabitants {
            inhabitants.set_room(most);
        }
        self
    }

    /// How many characters are here.
    pub fn characters(&self) -> usize {
        self.inhabitants.as_ref().map_or(0, Inhabitants::len)
    }

    pub(crate) fn universe(&self) -> Option<&dyn Universe> {
        self.inhabitants
            .as_ref()
            .map(|inhabitants| inhabitants.universe.as_ref())
    }

    pub(crate) fn has_character(&self, character: EntityId) -> bool {
        self.inhabitants
            .as_ref()
            .is_some_and(|inhabitants| inhabitants.lives_here(character))
    }

    /// Sends a character on an errand. False if there is no such character, or if it refuses.
    pub fn ask(&mut self, character: EntityId, errand: &Errand) -> bool {
        let now = self.tick;
        self.inhabitants
            .as_mut()
            .is_some_and(|inhabitants| inhabitants.ask(now, character, errand))
    }

    /// What the characters said since the last call, one character after another, and in the order in
    /// which each one said it. Only the last tick is kept: the next one drops what nobody took.
    pub fn take_words(&mut self) -> Vec<Said> {
        self.inhabitants
            .as_mut()
            .map_or_else(Vec::new, Inhabitants::take_words)
    }

    /// Puts up to `rides` rides of the universe on `lanes`, driven by nobody, with [`Following`]. One for which no
    /// place is found is left out. Call it after [`Self::inhabited`], with 0 characters if nobody walks: without a
    /// universe there is nothing to ride, and the call does nothing.
    #[must_use]
    pub fn with_traffic(self, lanes: Lanes, rides: usize) -> Self {
        self.with_traffic_in(lanes, rides, None)
    }

    /// The same, in one zone among others, where the cuts say. Rides then go on in the next zone.
    #[must_use]
    pub fn with_traffic_in(self, lanes: Lanes, rides: usize, zone: Option<(ZoneId, Cuts)>) -> Self {
        let Some(inhabitants) = &self.inhabitants else {
            return self;
        };
        let universe = inhabitants.universe.as_ref();
        let start = self.world.start;
        let traffic = match zone {
            None => Following::new(universe, lanes, rides, start),
            Some(zone) => Following::in_zone(universe, lanes, rides, start, zone),
        };
        self.shared_by(Box::new(traffic))
    }

    /// Takes the rides of `traffic`, whatever drives them: this is how a universe brings its own driving. They stay in this
    /// zone.
    #[must_use]
    pub fn driven_by(self, traffic: Box<dyn Traffic>) -> Self {
        self.shared_by(Box::new(Alone(traffic)))
    }

    fn shared_by(mut self, traffic: Box<dyn SharedTraffic>) -> Self {
        // Their IDs belong to the rides now.
        self.players.split_off(&EntityId(FIRST_CHARACTER));
        let first = FIRST_RIDE + self.numbers;
        self.in_traffic = (first..)
            .map(EntityId)
            .take(traffic.states().len())
            .collect();
        self.traffic = Some(traffic);
        self
    }

    /// Stands up to `rides` rides of the universe beside the lanes of the world, for players to drive. One for which
    /// no place is found is left out. Call it after [`Self::inhabited`]: without a universe there is nothing to ride,
    /// and the call does nothing.
    #[must_use]
    pub fn with_rides(self, rides: usize) -> Self {
        self.with_rides_where(rides, |_| true)
    }

    /// The same, but only at the places for which `owns` is true: two zones must not stand a ride at the same one.
    #[must_use]
    pub fn with_rides_where(
        mut self,
        rides: usize,
        owns: impl Fn(Vec3) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.parked.owns = Arc::new(owns);
        let Some(inhabitants) = &self.inhabitants else {
            return self;
        };
        let universe = inhabitants.universe.as_ref();
        self.parked.place(universe, &self.world, rides);
        self
    }

    /// Takes the motions that `judge` takes, instead of those within [`crate::Limits`]: what flies has no ground to
    /// stay on.
    #[must_use]
    pub fn judged_by(mut self, judge: Box<dyn Judge>) -> Self {
        self.parked.judge = judge;
        self
    }

    /// Lets `crashes` say what happens to rides that meet, instead of [`Boxes`].
    #[must_use]
    pub fn crashing_by(mut self, crashes: Box<dyn Crashes>) -> Self {
        self.crashes = crashes;
        self
    }

    /// How many rides stand, or are driven by a player.
    pub fn parked(&self) -> usize {
        self.parked.len()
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

    /// The players in the order of their IDs, then the characters, then the rides of the traffic and those that stand,
    /// each in the order of theirs. A character that takes the place of another has a new ID, so theirs are in no
    /// order.
    pub fn walkers(&self) -> impl ExactSizeIterator<Item = Walker> + '_ {
        let universe = self.universe();
        let players = self.players.iter().map(move |(&id, player)| {
            let mut state = player.state(id, universe);
            state.stance = player.firing(self.tick).unwrap_or(state.stance);
            let aboard = self.parked.aboard(id);
            state.aboard = aboard.as_ref().map(|aboard| aboard.ride);
            let controlled = Controlled {
                placed: aboard.map(|aboard| aboard.placed),
                ..player.controlled()
            };
            Walker {
                state,
                controlled: Some(controlled),
            }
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
            .flat_map(|traffic| traffic.states().iter().enumerate())
            .zip(&self.in_traffic)
            .map(|((number, on_lane), &id)| (id, *self.slides.shown(number, on_lane)))
            .chain(self.parked.states())
            .map(|(id, ride)| Walker {
                state: EntityState {
                    id,
                    kind: ride.kind,
                    stance: StanceId::default(),
                    health: Health::FULL,
                    position: ride.position,
                    velocity: ride.velocity,
                    heading: ride.heading,
                    lean: ride.lean,
                    aboard: None,
                },
                controlled: None,
            });
        Counted {
            items: players.chain(characters).chain(rides),
            left: self.players.len() + self.characters() + self.rides() + self.parked(),
        }
    }

    /// How many times an entity could not appear because every place was taken.
    pub fn turned_away(&self) -> u64 {
        self.turned_away
    }

    /// The harm done in the last step.
    pub fn harms(&self) -> &[Harm] {
        &self.harms
    }

    /// Takes health away, and nothing else does. An entity that was out already takes nothing more. All of `blows` count,
    /// and only then does anyone go out. A blow to nobody is ignored.
    pub fn strike(&mut self, blows: &[Blow]) {
        let first = self.harms.len();
        for &Blow { by, target, harm } in blows {
            let struck = match self.players.get_mut(&target) {
                Some(player) => player.life.hurt(harm).then_some(player.pose.position),
                None => self
                    .inhabitants
                    .as_mut()
                    .and_then(|inhabitants| inhabitants.hurt(target, harm)),
            };
            if let Some(position) = struck {
                self.harms.push(Harm {
                    by,
                    target,
                    harm,
                    out: false,
                    position,
                });
            }
        }
        for harm in &mut self.harms[first..] {
            harm.out = if let Some(player) = self.players.get_mut(&harm.target) {
                player.fall(self.tick);
                !player.life.is_up()
            } else {
                self.inhabitants
                    .as_mut()
                    .is_some_and(|inhabitants| inhabitants.fall(harm.target, self.tick))
            };
            if !harm.out {
                self.pains.push((harm.target, harm.by));
            }
        }
    }

    /// Applies `inputs` in order, then moves everyone by one tick. The new tick is `now`, or the
    /// one after the last if `now` is not later.
    pub fn step(&mut self, now: Tick, inputs: &[Input]) {
        // What the characters notice and the rides brake for: everyone as at the end of the last tick, which is also what
        // the players have been told. Taken before the tick changes what is shown.
        let seen: Vec<EntityState> = if self.inhabitants.is_some() || self.traffic.is_some() {
            self.walkers()
                .map(|walker| walker.state)
                .chain(self.others.last())
                .collect()
        } else {
            Vec::new()
        };
        // Also as at the end of the last tick.
        let mut in_the_way = if self.traffic.is_some() {
            self.in_the_way(&seen)
        } else {
            Vec::new()
        };
        self.tick = now.max(Tick(self.tick.0 + 1));
        let tick = self.tick;
        let mut abroad = self.abroad();
        if self.traffic.is_some() {
            let boxes = abroad.iter().map(|one| &one.at);
            in_the_way.extend(boxes.flat_map(outline));
        }
        self.harms.clear();
        self.away.clear();
        // In the order of their first input.
        let mut new: Vec<Input> = Vec::new();
        let mut waiting: BTreeMap<EntityId, usize> = BTreeMap::new();
        for &input in inputs {
            if self.belongs_to_the_zone(input.entity) {
                continue;
            }
            if let Some(player) = self.players.get_mut(&input.entity) {
                if input.seen >= player.loaded && input.number() > player.number {
                    player.number = input.number();
                    player.wish = input.wish;
                    player.heard = tick;
                    player.board = input.board.or(player.board);
                    player.motion = input.motion;
                    player.take_shots(&input.shots);
                }
            } else if input.seen < self.loaded {
                // Meant for another world.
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
        self.fire();
        let coming = std::mem::take(&mut self.coming);
        self.strike(&coming);
        self.walk_all(&seen);
        if let Some(inhabitants) = &mut self.inhabitants {
            inhabitants.make_way(&self.world, self.body, &seen);
            inhabitants.replace(&self.world, self.body, tick);
        }
        if let Some(traffic) = &mut self.traffic {
            traffic.step(&in_the_way);
        }
        self.parked
            .step(&self.world, self.body, &mut self.players, tick);
        self.take_pushes_in();
        self.collide(&abroad);
        self.collide_across(&mut abroad);
        self.contacts.forget(tick);
        self.parked.carry(&self.world, &mut self.players, self.tick);
        self.run_over();
        // After the others have moved, so that nobody walks onto a newcomer in its first state.
        self.appear(&new);
        self.remember();
    }

    /// What the traffic must not run into: whoever is on foot, and the rides that it does not drive.
    fn in_the_way(&self, seen: &[EntityState]) -> Vec<Obstacle> {
        let on_foot = seen
            .iter()
            .filter(|state| state.id.0 < FIRST_RIDE && state.aboard.is_none())
            .map(|state| Obstacle {
                at: state.position,
                gives_way: true,
            });
        let boxes = self
            .parked
            .boxes()
            .map(|(_, at)| at)
            .chain(self.slides.boxes());
        on_foot.chain(boxes.flat_map(outline)).collect()
    }

    /// The rides of other zones that no traffic drives, from west to east. Each goes on as it was last shown.
    fn abroad(&mut self) -> Vec<Abroad> {
        let Some(inhabitants) = &self.inhabitants else {
            return Vec::new();
        };
        let universe = inhabitants.universe.as_ref();
        let mut abroad = Vec::new();
        self.contacts.slide(&self.world);
        for (seen, state) in self.others.rides() {
            let kind = self.kinds.entry(state.kind);
            let Some(ride) = *kind.or_insert_with(|| ride_like(universe, state.kind)) else {
                continue;
            };
            let late = self.tick.0.saturating_sub(seen.0);
            if late > LOOKS_BACK {
                continue;
            }
            let velocity = state.velocity;
            let on = |ticks: u64| {
                let time = (0..ticks).map(|_| TICK).sum::<f32>();
                Vec3::new(
                    state.position.x + velocity.x * time,
                    state.position.y + velocity.y * time,
                    state.position.z + velocity.z * time,
                )
            };
            let unpushed = RideState {
                kind: state.kind,
                position: on(late),
                velocity,
                heading: state.heading,
                lean: state.lean,
            };
            let (at, was) = match self.contacts.guess(state.id, seen) {
                Some(guess) => (guess, guess.state.position),
                None => (
                    Placed {
                        ride,
                        state: unpushed,
                    },
                    on(late.saturating_sub(1)),
                ),
            };
            abroad.push(Abroad {
                id: state.id,
                seen,
                at,
                was,
                unpushed,
            });
        }
        abroad.sort_by(|a, b| {
            let east = |one: &Abroad| one.at.state.position.x;
            east(a).total_cmp(&east(b))
        });
        abroad
    }

    /// Does to the rides here what crashes with those of other zones did to them.
    fn take_pushes_in(&mut self) {
        let parked = &self.parked;
        // The ride is here now, so nobody else will answer.
        let here = self.contacts.waiting_for(|ride| parked.has(ride));
        for push in &here {
            self.contacts.hear(push, self.tick);
        }
        for push in std::mem::take(&mut self.pushes).into_iter().chain(here) {
            if self.contacts.take(&push, self.tick) {
                self.parked.push(&self.world, &push, self.tick);
            }
        }
    }

    /// Works out who of this zone hits whom of another. The zone of the ride with the lowest ID decides for both, so the
    /// other one leaves it alone.
    fn collide_across(&mut self, abroad: &mut [Abroad]) {
        if abroad.is_empty() {
            return;
        }
        let (world, crashes) = (self.world.as_ref(), self.crashes.as_ref());
        let longest = |one: &Abroad| one.at.reach() + one.at.gone(one.was);
        let reach = abroad.iter().map(longest).fold(0.0, f32::max);
        let places: Vec<f32> = abroad.iter().map(|one| one.at.state.position.x).collect();
        // Those that a crash moves in this tick stay in their place in the list, less than their own length away.
        let near = |own: &Placed, was: Vec3| {
            let (x, reach) = (
                own.state.position.x,
                2.0 * reach + own.reach() + own.gone(was),
            );
            let first = places.partition_point(|&east| east < x - reach);
            first..places.partition_point(|&east| east <= x + reach)
        };
        let tick = self.tick;
        let contacts = &mut self.contacts;
        let mut decide = |id: EntityId, own: &Placed, was: Vec3, other: &mut Abroad| {
            if id >= other.id || !contacts.can_decide(id, other.id, other.seen) {
                return None;
            }
            let [first, second] = meet(crashes, own, was, &other.at, other.was)?;
            let push = Push {
                by: id,
                target: other.id,
                decided: tick,
                seen: other.seen,
                before: other.at.state,
                after: second,
            };
            // Its zone may hear of several pushes in any order, so none counts on another.
            contacts.decide(push.from(other.unpushed));
            other.at.state = second;
            other.was = second.position;
            contacts.guess_from(other.id, other.at);
            Some(first)
        };
        let ids: Vec<EntityId> = self.parked.boxes().map(|(id, _)| id).collect();
        for id in ids {
            for other in near(&self.parked.at(id), self.parked.from(id)) {
                let (own, was) = (self.parked.at(id), self.parked.from(id));
                if let Some(after) = decide(id, &own, was, &mut abroad[other]) {
                    self.parked.knock(world, id, after, tick);
                }
            }
        }
        let Some(traffic) = self.traffic.as_deref_mut() else {
            return;
        };
        for number in 0..traffic.states().len() {
            let id = self.in_traffic[number];
            let own = shown(traffic, &self.slides, number);
            for other in near(&own, own.state.position) {
                let own = shown(traffic, &self.slides, number);
                if let Some(after) = decide(id, &own, own.state.position, &mut abroad[other]) {
                    self.slides.knock(world, traffic, number, own, after);
                }
            }
        }
    }

    /// Takes the rides of the traffic that were hit back to their lanes, then works out who hits whom now. Those that the
    /// traffic drives keep out of each other's way, so each pair has another one in it.
    fn collide(&mut self, abroad: &[Abroad]) {
        let (world, crashes) = (self.world.as_ref(), self.crashes.as_ref());
        let boxes: Vec<(EntityId, Placed)> =
            self.parked.boxes().map(|(id, at)| (id, *at)).collect();
        if let Some(traffic) = self.traffic.as_deref_mut() {
            let on_foot: Vec<Vec3> =
                on_foot(&self.players, &self.parked, self.inhabitants.as_ref())
                    .map(|(_, at)| at)
                    .collect();
            let radius = self.body.radius();
            self.slides.step(world, traffic, |there| {
                boxes.iter().all(|(_, one)| !there.touches(one))
                    && abroad.iter().all(|one| !there.touches(&one.at))
                    && on_foot.iter().all(|&at| there.away(at) > radius)
            });
        }
        // From west to east, with the largest reach of all, so that each looks only at those near it.
        let mut order: Vec<(f32, EntityId)> = boxes
            .iter()
            .map(|&(id, one)| (one.state.position.x, id))
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let longest =
            |&(id, one): &(EntityId, Placed)| one.reach() + one.gone(self.parked.from(id));
        let reach = boxes.iter().map(longest).fold(0.0, f32::max);
        for (at, &(x, one)) in order.iter().enumerate() {
            let near = order[at + 1..].iter();
            for &(_, other) in near.take_while(|&&(east, _)| east <= x + 2.0 * reach) {
                if let Some([first, second]) = meet(
                    crashes,
                    &self.parked.at(one),
                    self.parked.from(one),
                    &self.parked.at(other),
                    self.parked.from(other),
                ) {
                    self.parked.knock(world, one, first, self.tick);
                    self.parked.knock(world, other, second, self.tick);
                    let (a, b) = (one.min(other), one.max(other));
                    self.contacts.decided_here(a, b, self.tick);
                }
            }
        }
        let Some(traffic) = self.traffic.as_deref_mut() else {
            return;
        };
        let sliding: Vec<usize> = self.slides.numbers().collect();
        for number in 0..traffic.states().len() {
            let own = shown(traffic, &self.slides, number);
            let (x, reach) = (own.state.position.x, reach + own.reach());
            let first = order.partition_point(|&(west, _)| west < x - reach);
            let near = order[first..].iter();
            for &(_, one) in near.take_while(|&&(east, _)| east <= x + reach) {
                let hit = shown(traffic, &self.slides, number);
                if let Some([first, second]) = meet(
                    crashes,
                    &self.parked.at(one),
                    self.parked.from(one),
                    &hit,
                    hit.state.position,
                ) {
                    self.parked.knock(world, one, first, self.tick);
                    self.slides.knock(world, traffic, number, hit, second);
                }
            }
            for &one in sliding.iter().filter(|&&one| one != number) {
                let pushed = shown(traffic, &self.slides, one);
                let hit = shown(traffic, &self.slides, number);
                if let Some([first, second]) = crashes.crash(&pushed, &hit) {
                    self.slides.knock(world, traffic, one, pushed, first);
                    self.slides.knock(world, traffic, number, hit, second);
                }
            }
        }
    }

    /// Harms whoever a driver runs into.
    fn run_over(&mut self) {
        let radius = self.body.radius();
        let mut touching = BTreeMap::new();
        let mut blows = Vec::new();
        let across: Vec<(EntityId, Vec3)> = self
            .others
            .last()
            .filter(|one| one.id.0 < FIRST_RIDE && one.aboard.is_none())
            .filter(|one| one.health != Health::NONE)
            .map(|one| (one.id, one.position))
            .collect();
        for (driver, placed, was, speed) in self.parked.driven() {
            let Driving {
                harms_from,
                kills_from,
                ..
            } = placed.ride.driving;
            let steps = steps(placed.gone(was));
            let here = on_foot(&self.players, &self.parked, self.inhabitants.as_ref());
            for (target, at) in here.chain(across.iter().copied()) {
                let hits = (1..=steps).any(|step| {
                    let on = placed.on_the_way(was, share(step, steps));
                    on.away(at) <= radius && on.level(at.z, self.body.height())
                });
                if !hits {
                    continue;
                }
                // Until it leaves them, whatever its speed becomes.
                let again = self.run_over.contains_key(&(driver, target));
                if again || speed >= harms_from {
                    touching.insert((driver, target), self.tick);
                }
                if !again && speed >= harms_from {
                    let share = (speed - harms_from) / (kills_from - harms_from);
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "from 1 to 100"
                    )]
                    let harm = (share * 100.0).clamp(1.0, 100.0) as u8;
                    blows.push(Blow {
                        by: driver,
                        target,
                        harm,
                    });
                }
            }
        }
        // The pictures of one of another zone can be lost for a while. It has not moved out of the way for that.
        let unseen = |target: EntityId| !self.has(target) && self.others.get(target).is_none();
        let still = self.run_over.iter().filter(|&(&(driver, target), at)| {
            self.tick.0.saturating_sub(at.0) < UNSEEN_FOR
                && unseen(target)
                && self.parked.aboard(driver).is_some()
        });
        touching.extend(still.map(|(&pair, &at)| (pair, at)));
        self.run_over = touching;
        self.deal(blows);
    }

    /// Fires the next shot of each player that can. All of them are worked out before any harm is done.
    fn fire(&mut self) {
        let Some(inhabitants) = &self.inhabitants else {
            return;
        };
        let universe = inhabitants.universe.as_ref();
        let mut blows = Vec::new();
        // The bodies of other zones, at each tick that a shooter saw.
        let mut across: BTreeMap<Tick, Record> = BTreeMap::new();
        for (&id, player) in &mut self.players {
            let Some(shot) = player.next_shot(self.tick) else {
                continue;
            };
            let aboard = self.parked.aboard(id);
            let own = EntityState {
                aboard: aboard.as_ref().map(|aboard| aboard.ride),
                ..player.state(id, Some(universe))
            };
            let Some(ability) = universe.ability(&own) else {
                player.drop_shots();
                continue;
            };
            player.fire(&ability, self.tick);
            let mut from = eyes(self.body, player.pose.position);
            // The eyes of a driver are not above the roof.
            if let Some(aboard) = &aboard {
                from.z = from.z.min(player.pose.position.z + aboard.height);
            }
            let Some(ray) = Ray::new(from, shot.at, ability.range) else {
                continue;
            };
            // Whoever is aboard looks where the ride does.
            if aboard.is_none() {
                player.pose.face(ray.way.x, ray.way.y);
            }
            let ray = match self.world.collisions.first_hit(from, ray.end()) {
                Some(wall) => ray.up_to(wall.point),
                None => ray,
            };
            let seen = shot.seen.min(self.tick);
            let across = across
                .entry(seen)
                .or_insert_with(|| Record::new(seen, self.others.at(seen)));
            let hit = [self.past.at(seen), Some(&*across)]
                .into_iter()
                .filter_map(|bodies| bodies?.nearest(&ray, self.body, id))
                .min_by(nearer);
            if let Some((_, target)) = hit {
                blows.push(Blow {
                    by: id,
                    target,
                    harm: ability.harm,
                });
            }
        }
        self.deal(blows);
    }

    /// Strikes those that are here, and keeps the blows to the others for their zone.
    fn deal(&mut self, blows: Vec<Blow>) {
        let (here, away): (Vec<Blow>, Vec<Blow>) =
            blows.into_iter().partition(|blow| self.has(blow.target));
        self.away.extend(away);
        self.strike(&here);
    }

    fn has(&self, entity: EntityId) -> bool {
        self.players.contains_key(&entity)
            || self
                .inhabitants
                .as_ref()
                .is_some_and(|inhabitants| inhabitants.has(entity))
    }

    /// Records where everyone who is up stands at the end of this tick.
    fn remember(&mut self) {
        self.others.forget(self.tick);
        let Some(inhabitants) = &self.inhabitants else {
            return;
        };
        let players = self
            .players
            .iter()
            .filter(|(_, player)| player.life.is_up())
            .map(|(&id, player)| (id, player.pose.position));
        self.past
            .record(self.tick, players.chain(inhabitants.bodies()));
    }

    fn remove_silent(&mut self) {
        let tick = self.tick;
        let left = &mut self.left;
        let just_left = &mut self.just_left;
        just_left.clear();
        self.players.retain(|&id, player| {
            let silent = tick.0 - player.heard.0 >= LEAVES_AFTER;
            if silent {
                left.insert(id, tick);
                just_left.push((id, player.traveller()));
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
            .iter_mut()
            .filter(|&(&id, ref player)| player.life.is_up() && self.parked.aboard(id).is_none())
            .map(|(_, player)| {
                if self.tick.0 - player.heard.0 >= STOPS_AFTER {
                    // It holds itself as before.
                    player.wish = Wish::STAY.with_stance(player.wish.stance());
                }
                let (east, north) = (player.wish.east(), player.wish.north());
                // It faces where it fired until it can fire again.
                if player.firing(self.tick).is_none() {
                    player.pose.face(east, north);
                }
                (&mut player.pose, (east * stride, north * stride))
            })
            .collect();
        let pains = std::mem::take(&mut self.pains);
        if let Some(inhabitants) = &mut self.inhabitants {
            inhabitants.feel(self.tick, &pains, seen);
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

    /// Gets up those who are due, then lets the newcomers in, each at a free place.
    fn appear(&mut self, new: &[Input]) {
        let due: Vec<Arrival> = self
            .players
            .iter()
            .filter(|(_, player)| {
                matches!(player.life, Life::Out { since } if self.tick.0 - since.0 >= GETS_UP_AFTER)
            })
            .map(|(&id, player)| Arrival::Up(id, player.pose.position))
            .take(MOST_GETTING_UP)
            .collect();
        if new.is_empty() && due.is_empty() {
            return;
        }
        let standing = self
            .players
            .values()
            .map(|player| player.pose.position)
            .chain(self.inhabitants.iter().flat_map(Inhabitants::positions));
        let mut taken = Taken::new(self.body, standing);
        let arrivals = due.into_iter().chain(new.iter().map(Arrival::New));
        // The others come with their next inputs: a restart must not stall on all the players.
        for arrival in arrivals.take(MOST_APPEARING) {
            // An entity with no place stays out. A later tick asks again.
            let (world, body) = (&self.world, self.body);
            let place = match arrival {
                Arrival::New(_) => self.places.free(world, body, &mut taken),
                Arrival::Up(_, fell) => self.places.far_from(fell, world, body, &mut taken),
            };
            let Some(position) = place else {
                self.turned_away += 1;
                continue;
            };
            taken.add(position);
            match arrival {
                Arrival::New(input) => self.enter(input, position),
                Arrival::Up(id, _) => {
                    if let Some(player) = self.players.get_mut(&id) {
                        player.get_up(Pose::new(position, player.pose.heading), self.tick);
                    }
                }
            }
        }
    }

    /// Puts an entity at a place where its body is known to fit. Never one with the ID of a
    /// character or of a ride.
    pub fn enter(&mut self, input: &Input, position: Vec3) {
        if self.belongs_to_the_zone(input.entity) {
            return;
        }
        self.left.remove(&input.entity);
        let player = Player::new(input, Pose::new(position, 0.0), self.tick, self.loaded);
        self.players.insert(input.entity, player);
    }
}
