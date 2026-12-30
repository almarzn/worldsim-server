//! Characters that change zone, on a bus that loses, repeats and delays messages, with servers that die
//! (`proofs/handover` and `proofs/hit`).

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use common::still_world;
use worldsim_bus::{Faults, MemoryNetwork, MemoryZoneBus, MustArrive, Place, ZoneBus, ZoneNews};
use worldsim_core::{
    Ability, Character, EntityId, EntityState, Go, Health, KindId, Order, Record, Sense, Shot,
    ShotNumber, Shots, Signs, StanceId, Tick, Universe, Value, Vec3, Wish, ZoneId,
};
use worldsim_snapshots::{Epoch, MemorySnapshots, MemoryStore, Question, Store};
use worldsim_world_messages::Timestamp;
use worldsim_zone_server::{
    Area, Body, Border, FIRST_CHARACTER, Input, Kernel, Passer, Simulation,
};
use worldsim_zones::ZoneLayout;

const WEST: ZoneId = ZoneId(0);
const EAST: ZoneId = ZoneId(1);
const SHOOTER: EntityId = EntityId(1);
const FIRST: u64 = 1000;
const SECOND: u64 = 20;
/// Each message to another zone is lost once in five times, and so is each answer. Then a crossing starts again.
const AWAY: u64 = 5 * SECOND;
const BAD: Faults = Faults {
    lost: 20,
    repeated: 20,
    longest_delay: 4,
};

/// The line goes from south to north through the origin.
#[derive(Clone, Copy, Default)]
struct Halves {
    /// The 60 m west of the line are in the east too. Their middle is nearer to the line than anyone goes before it
    /// changes zone by itself.
    strip: bool,
}

impl ZoneLayout for Halves {
    fn owner(&self, position: Vec3) -> ZoneId {
        let line = if self.strip { -60.0 } else { 0.0 };
        if position.x < line { WEST } else { EAST }
    }

    fn neighbors(&self, zone: ZoneId) -> Vec<ZoneId> {
        vec![if zone == WEST { EAST } else { WEST }]
    }
}

/// Its characters pace to and fro over the line. A shot takes one hundredth of a health.
struct Pacers {
    harm: u8,
}

/// Its stance tells how often it has turned around, so a mind that starts again shows.
struct Pacer {
    turns: u16,
    pains: u16,
}

impl Universe for Pacers {
    fn player(&self) -> KindId {
        KindId(1)
    }

    fn player_stance(&self, _: StanceId) -> StanceId {
        StanceId(0)
    }

    fn ability(&self, own: &EntityState) -> Option<Ability> {
        (own.id == SHOOTER).then_some(Ability {
            range: 200.0,
            harm: self.harm,
            cooldown: 2,
            stance: StanceId(1),
        })
    }

    fn character(&self, seed: u64) -> Box<dyn Character> {
        let turns = u16::from(seed.is_multiple_of(2));
        Box::new(Pacer { turns, pains: 0 })
    }

    fn signs(&self, _: &EntityState) -> Signs {
        let (seen, heard) = (0.0, 0.0);
        Signs { seen, heard }
    }

    fn resume(&self, seed: u64, saved: &Record) -> Box<dyn Character> {
        match (saved.get(1), saved.get(2)) {
            (Some(turns), Some(pains)) => Box::new(Pacer { turns, pains }),
            _ => self.character(seed),
        }
    }
}

impl Character for Pacer {
    fn kind(&self) -> KindId {
        KindId(2)
    }

    fn save(&self, _: Tick) -> Record {
        Record::default().with(1, &self.turns).with(2, &self.pains)
    }

    fn notice(&mut self, _: Tick, _: &EntityState, _: &EntityState, sense: Sense) {
        self.pains += u16::from(sense == Sense::Pain);
    }

    fn think(&mut self, _: Tick, own: &EntityState) -> Order {
        let east = self.turns.is_multiple_of(2);
        if (own.position.x > 110.0 && east) || (own.position.x < -110.0 && !east) {
            self.turns += 1;
        }
        let x = if self.turns.is_multiple_of(2) {
            120.0
        } else {
            -120.0
        };
        Order {
            go: Go::To {
                goal: Vec3::new(x, own.position.y, 0.0),
                near: 1.0,
            },
            speed: 20.0,
            stance: StanceId(self.turns),
            wary: true,
        }
    }
}

fn runner() -> Body {
    Body::new(0.4, 1.8, 40.0).expect("a body")
}

type Zone = (Border<MemoryZoneBus, MemoryStore>, Simulation);

struct Game {
    now: u64,
    bus: MemoryNetwork,
    snapshots: MemorySnapshots,
    zones: [Option<Zone>; 2],
    servers: u32,
    /// How many characters each zone makes, and how many have room.
    own: [usize; 2],
    room: Option<usize>,
    fired: u32,
    harm: u8,
    /// Whether the player is there.
    played: bool,
    /// How far the clock of each zone is ahead, in ticks.
    ahead: [u64; 2],
    map: Halves,
    /// What the gateways heard in the last tick, before anyone left.
    shown: BTreeMap<EntityId, EntityState>,
    /// The hits that took health from each character, in either zone.
    hits: BTreeMap<EntityId, u32>,
}

impl Game {
    fn new(seed: u64, faults: Faults, own: [usize; 2], room: Option<usize>) -> Self {
        let mut game = Self {
            now: FIRST,
            bus: MemoryNetwork::new(seed, faults, Timestamp(0)),
            snapshots: MemorySnapshots::default(),
            zones: [None, None],
            servers: 0,
            own,
            room,
            fired: 0,
            harm: 1,
            played: true,
            ahead: [0, 0],
            map: Halves::default(),
            shown: BTreeMap::new(),
            hits: BTreeMap::new(),
        };
        let mut nowhere = Simulation::new(still_world(&[]), runner(), Tick(FIRST));
        nowhere.enter(&game.input(Shots::NONE), Vec3::new(-20.0, 0.0, 0.0));
        let traveller = nowhere.traveller(SHOOTER).expect("it has just entered");
        let record = worldsim_snapshots::Record {
            zone: WEST,
            epoch: Epoch::FIRST,
            state: traveller.encode(),
        };
        let entity = SHOOTER;
        game.write(entity, record);
        game.start(WEST);
        game.start(EAST);
        game
    }

    /// As a zone does that dies before it reads the answer.
    fn write(&self, entity: EntityId, record: worldsim_snapshots::Record) {
        let mut store = self.snapshots.store();
        store.ask(Question::Take { entity, record });
        let tick = u32::try_from(self.now - FIRST).expect("a short game");
        self.snapshots.advance(Duration::from_millis(50) * tick);
    }

    fn start(&mut self, zone: ZoneId) {
        let bus = self.bus.zone(Place::Zone(zone));
        let store = self.snapshots.store();
        let map = self.map;
        let border = Border::new(zone, Box::new(map), Vec3::default(), bus, store);
        let mut world = still_world(&[]);
        world.start = Vec3::new(if zone == WEST { -20.0 } else { 20.0 }, 0.0, 0.0);
        let own = self.own[zone.0 as usize];
        self.servers += 1;
        let now = self.now + self.ahead[zone.0 as usize];
        let pacers = Box::new(Pacers { harm: self.harm });
        let mut kernel = Simulation::new(world, runner(), Tick(now))
            .numbered(self.servers)
            .inhabited_where(pacers, own, move |at| map.owner(at) == zone);
        if let Some(most) = self.room {
            kernel = kernel.with_room(most);
        }
        self.zones[zone.0 as usize] = Some((border, kernel));
    }

    /// From the next tick on, the strip is in the other zone, and `own` characters live in each one.
    fn redraw(&mut self, own: [usize; 2]) {
        self.map.strip = !self.map.strip;
        self.own = own;
        let map = self.map;
        for (zone, running) in [WEST, EAST].into_iter().zip(&mut self.zones) {
            if let Some((border, kernel)) = running {
                border.redraw(Box::new(map), Tick(self.now + 1));
                kernel.redraw(Area {
                    zone,
                    owner: Arc::new(move |at| map.owner(at)),
                    start: Some(Vec3::new(if zone == WEST { -80.0 } else { 20.0 }, 0.0, 0.0)),
                    characters: own[zone.0 as usize],
                });
            }
        }
    }

    fn zone_of(&self, entity: EntityId) -> Option<ZoneId> {
        let zones = [WEST, EAST].into_iter().zip(&self.zones);
        let mut has = zones.filter(|(_, zone)| {
            let (_, kernel) = zone.as_ref().expect("a zone");
            kernel.walkers().any(|walker| walker.state.id == entity)
        });
        has.next().map(|(zone, _)| zone)
    }

    fn input(&self, shots: Shots) -> Input {
        Input {
            entity: SHOOTER,
            connection: 1,
            sequence: u32::try_from(self.now).expect("a short game"),
            seen: Tick(self.now),
            wish: Wish::STAY,
            shots,
            board: None,
            motion: None,
        }
    }

    /// The characters in the world, each of them once.
    fn characters(&self) -> BTreeMap<EntityId, EntityState> {
        let mut all = BTreeMap::new();
        for (_, kernel) in self.zones.iter().flatten() {
            for walker in kernel.walkers() {
                let state = walker.state;
                if state.id.0 >= FIRST_CHARACTER {
                    let twice = all.insert(state.id, state);
                    assert!(twice.is_none(), "{:?} is in both zones", state.id);
                }
            }
        }
        all
    }

    fn count(&self, zone: ZoneId) -> usize {
        let (_, kernel) = self.zones[zone.0 as usize].as_ref().expect("a zone");
        kernel.characters()
    }

    fn tick(&mut self, aim: Option<Vec3>) {
        self.tick_seeing(self.now, aim);
    }

    /// The player shoots at what stood there at the tick `seen`.
    fn tick_seeing(&mut self, seen: u64, aim: Option<Vec3>) {
        let shots = aim.map(|at| {
            self.fired += 1;
            Shot {
                number: ShotNumber(self.fired),
                seen: Tick(seen),
                at: Vec3::new(at.x, at.y, at.z + 1.0),
            }
        });
        let input = self.input(Shots::new(shots).expect("one shot"));
        self.now += 1;
        let tick = u32::try_from(self.now - FIRST).expect("a short game");
        self.snapshots.advance(Duration::from_millis(50) * tick);
        self.bus.advance(Timestamp(0));
        self.shown.clear();
        for (zone, ahead) in self.zones.iter_mut().zip(self.ahead) {
            let Some((border, kernel)) = zone else {
                continue;
            };
            let now = Tick(self.now + ahead);
            let mut inputs = Vec::from_iter(self.played.then_some(input));
            border.before(kernel, now, &mut inputs);
            Kernel::step(kernel, now, &inputs);
            for harm in kernel.harms() {
                *self.hits.entry(harm.target).or_default() += 1;
            }
            for walker in kernel.walkers() {
                let state = walker.state;
                if state.id.0 >= FIRST_CHARACTER {
                    let twice = self.shown.insert(state.id, state);
                    assert!(twice.is_none(), "{:?} shows twice", state.id);
                }
            }
            border.after(kernel);
        }
    }

    fn wait(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.tick(None);
        }
    }
}

/// Looks at everyone at every tick.
#[derive(Default)]
struct Watch {
    /// Each one as last seen, when, and how often it was seen on the other side of the line.
    last: BTreeMap<EntityId, (EntityState, u64)>,
    crossed: u32,
}

impl Watch {
    fn look(&mut self, game: &Game, longest_away: u64) {
        for (&id, &state) in &game.shown {
            if let Some((before, at)) = self.last.get(&id) {
                let away = game.now - at;
                assert!(away <= longest_away, "{id:?} was away for {away} ticks");
                let turned = state.stance.0 - before.stance.0;
                // One that has just appeared has not thought yet, and shows no stance of its own.
                let is_new = before.velocity == Vec3::default() && before.stance == StanceId(0);
                assert!(
                    turned <= 1 || is_new && turned == 2,
                    "{id:?} forgot: {before:?}, then {state:?}"
                );
                let far = (state.position.x - before.position.x).abs();
                // One tick at 20 m/s, and an `f32` is a little off.
                assert!(far < 1.001, "{id:?} jumped {far} m");
                self.crossed += u32::from((before.position.x < 0.0) != (state.position.x < 0.0));
            }
            self.last.insert(id, (state, game.now));
        }
    }
}

#[test]
fn whoever_changes_zone_goes_on_as_if_nothing_had_happened() {
    let mut crossed = 0;
    for seed in 0..10 {
        let mut game = Game::new(seed, BAD, [6, 6], None);
        let mut watch = Watch::default();
        let mut own = BTreeSet::new();
        for _ in 0..60 * SECOND {
            game.wait(1);
            watch.look(&game, AWAY);
            if own.is_empty() {
                own = game.characters().into_keys().collect();
            }
        }
        // Whoever is on its way is seen again within this time.
        for _ in 0..AWAY {
            game.wait(1);
            watch.look(&game, AWAY);
        }
        let seen_at = |id| game.now - watch.last[id].1;
        let lost: Vec<_> = own.iter().filter(|id| seen_at(id) > AWAY).collect();
        assert!(lost.is_empty(), "seed {seed}: {lost:?}");
        crossed += watch.crossed;
    }
    assert!(crossed > 500, "{crossed}");
}

/// It is less than 60 m from the line, so it would never go by itself.
#[test]
fn whoever_is_on_ground_given_away_goes_with_it() {
    for seed in 0..10 {
        let mut game = Game::new(seed, Faults::NONE, [40, 6], None);
        game.wait(2 * SECOND);
        let all = game.characters();
        let on_strip = |state: &&EntityState| (-55.0..-5.0).contains(&state.position.x);
        let mut going: Vec<EntityId> = all
            .values()
            .filter(on_strip)
            .map(|state| state.id)
            .collect();
        going.push(SHOOTER);
        going.retain(|&id| game.zone_of(id) == Some(WEST));
        assert!(going.len() > 5, "seed {seed}: only {}", going.len());
        game.redraw([40 - going.len() + 1, 6 + going.len() - 1]);
        let mut watch = Watch::default();
        for _ in 0..SECOND {
            game.wait(1);
            watch.look(&game, 4);
            going.retain(|&id| game.zone_of(id) != Some(EAST));
        }
        assert_eq!(going, [], "seed {seed}");
    }
}

/// Those who move with their ground take up to 10 s, and nobody comes nor goes in their place until then.
#[test]
fn a_zone_makes_as_many_characters_as_its_map_says() {
    let mut now = FIRST;
    let mut zone = Simulation::new(still_world(&[]), runner(), Tick(now))
        .inhabited(Box::new(Pacers { harm: 1 }), 5)
        .with_room(1000);
    for characters in [9, 2, 0, 4] {
        let before = zone.characters();
        zone.redraw(Area {
            zone: WEST,
            owner: Arc::new(|_| WEST),
            start: Some(Vec3::default()),
            characters,
        });
        for _ in 0..9 * SECOND {
            now += 1;
            zone.step(Tick(now), &[]);
            assert_eq!(zone.characters(), before);
        }
        for _ in 0..3 * SECOND {
            now += 1;
            zone.step(Tick(now), &[]);
        }
        assert_eq!(zone.characters(), characters);
    }
}

#[test]
fn a_ground_that_changes_hands_all_the_time_loses_and_doubles_nobody() {
    for seed in 0..8 {
        let mut game = Game::new(seed, BAD, [6, 6], None);
        let mut watch = Watch::default();
        let mut own = BTreeSet::new();
        for number in 0..120 * SECOND {
            if number % (10 * SECOND) == 5 * SECOND {
                game.redraw([6, 6]);
            }
            game.wait(1);
            watch.look(&game, AWAY);
            if own.is_empty() {
                own = game.characters().into_keys().collect();
            }
            // In the last ones only: whoever its server had is gone with it.
            if seed >= 4 && number % (13 * SECOND) == 12 * SECOND {
                let zone = if number % 2 == 0 { WEST } else { EAST };
                game.zones[zone.0 as usize] = None;
                game.start(zone);
                own.clear();
            }
        }
        let seen_at = |id| game.now - watch.last[id].1;
        let lost: Vec<_> = own.iter().filter(|id| seen_at(id) > AWAY).collect();
        assert!(lost.is_empty(), "seed {seed}: {lost:?}");
        assert!(watch.crossed > 50, "seed {seed}: {}", watch.crossed);
    }
}

/// Each shot aims at the character nearest to where one changes zone.
fn shoot(game: &mut Game, ticks: u64, mut each: impl FnMut(&mut Game)) {
    for number in 0..ticks {
        let near = |state: &EntityState| (state.position.x.abs() - 75.0).abs();
        let seen = game.characters().into_values();
        let aim = seen.min_by(|a, b| near(a).total_cmp(&near(b)));
        game.tick(aim.filter(|_| number % 10 == 0).map(|state| state.position));
        each(game);
    }
}

/// Its hits, and how many shots there were.
fn shoot_and_count(seed: u64, faults: Faults) -> (u32, u32) {
    let mut game = Game::new(seed, faults, [6, 6], None);
    game.wait(20);
    shoot(&mut game, 60 * SECOND, |_| {});
    game.wait(10 * SECOND);
    for (id, state) in game.characters() {
        let hits = game.hits.get(&id).copied().unwrap_or_default();
        let health = u32::from(state.health.percent());
        assert_eq!(health, 100 - hits, "seed {seed}, {id:?}");
    }
    (game.hits.values().sum(), game.fired)
}

#[test]
fn a_shot_at_whoever_changes_zone_counts_once() {
    for seed in 0..5 {
        let (hits, fired) = shoot_and_count(seed, Faults::NONE);
        assert_eq!(hits, fired, "seed {seed}");
        // Whoever runs is a meter further when one picture is lost, and then the shot misses.
        let (hits, fired) = shoot_and_count(seed, BAD);
        assert!(hits * 10 > fired * 5, "{hits} of {fired}");
    }
}

/// `broken-just-left` of the model. The screen still shows it, but no zone does, and the store has never heard of it.
#[test]
fn a_shot_at_whoever_has_just_left_counts() {
    for (seed, late) in (0..20).flat_map(|seed| [(seed, 0), (seed, 2)]) {
        let faults = if seed == 0 { Faults::NONE } else { BAD };
        let mut game = Game::new(seed, faults, [1, 0], None);
        let id = *game.characters().keys().next().expect("one");
        let mut last = game.characters()[&id];
        while let Some(&state) = game.characters().get(&id) {
            last = state;
            game.wait(1);
        }
        // It took one more step before it left.
        let (seen, mut at) = (game.now, last.position);
        at.x += last.velocity.x / 20.0;
        game.wait(late);
        game.tick_seeing(seen, Some(at));
        game.wait(12 * SECOND);
        assert_eq!(game.hits.get(&id), Some(&1), "seed {seed}, {late} later");
    }
}

#[test]
fn servers_that_die_double_nobody_and_bring_nobody_back() {
    for seed in 0..8 {
        let mut game = Game::new(seed, BAD, [6, 6], None);
        let mut watch = Watch::default();
        let mut dies = 60 + seed * 7;
        shoot(&mut game, 90 * SECOND, |game| {
            // Whoever is on its way while a server dies can wait for the next one.
            watch.look(game, AWAY);
            dies -= 1;
            if dies == 0 {
                dies = 90 + seed * 5;
                let zone = if game.now % 2 == 0 { WEST } else { EAST };
                game.zones[zone.0 as usize] = None;
                game.start(zone);
            }
        });
        assert!(watch.crossed > 30, "seed {seed}: {}", watch.crossed);
        for (id, state) in game.characters() {
            let hits = game.hits.get(&id).copied().unwrap_or_default();
            assert!(u32::from(state.health.percent()) + hits >= 100, "{id:?}");
        }
    }
}

/// Its neighbor fills the places of those that left, so without this the crowd would only grow. With nobody there, no
/// player makes anyone go.
#[test]
fn the_crowd_does_not_grow_for_ever() {
    for played in [true, false] {
        let mut game = Game::new(1, Faults::NONE, [30, 30], Some(150));
        game.played = played;
        let mut most = 0;
        let mut seen = BTreeSet::new();
        for _ in 0..3 * 60 * SECOND {
            game.wait(1);
            for (zone, is_west) in game.zones.iter().zip([true, false]) {
                let (_, kernel) = zone.as_ref().expect("a zone");
                for walker in kernel.walkers() {
                    let state = walker.state;
                    // A zone that makes them on the other side makes them for its neighbor.
                    let far = if is_west {
                        state.position.x
                    } else {
                        -state.position.x
                    };
                    assert!(!seen.insert(state.id) || far < 2.0, "{state:?}");
                }
            }
            most = most.max(game.count(WEST) + game.count(EAST));
        }
        let now = [WEST, EAST].map(|zone| game.count(zone));
        assert!(now.iter().all(|&count| count >= 25), "{now:?}");
        assert!(most < 100, "played: {played}, {most}, then {now:?}");
        // Nobody would see those on top go.
        assert!(played || now.iter().sum::<usize>() <= 62, "{now:?}");
    }
}

/// Hears what goes to one zone, and says it again.
struct Tap(MemoryZoneBus);

impl Tap {
    fn on(game: &Game, zone: ZoneId) -> Self {
        Self(game.bus.zone(Place::Zone(zone)))
    }

    fn heard(&mut self) -> Vec<MustArrive> {
        let news = std::iter::from_fn(|| self.0.receive());
        news.filter_map(|news| match news {
            ZoneNews::MustArrive { message, .. } => Some(message),
            ZoneNews::Passing(_) | ZoneNews::Acknowledged(_) => None,
        })
        .collect()
    }

    /// Whether it is answered within half a second.
    fn is_answered(game: &mut Game, message: MustArrive) -> bool {
        let mut again = game.bus.zone(Place::Zone(ZoneId(9)));
        again
            .send_until_acknowledged(message)
            .expect("a small message");
        (0..10).any(|_| {
            game.wait(1);
            matches!(again.receive(), Some(ZoneNews::Acknowledged(_)))
        })
    }
}

fn zone_of(game: &Game, id: EntityId) -> Option<ZoneId> {
    let has = |zone: &&ZoneId| {
        let (_, kernel) = game.zones[zone.0 as usize].as_ref().expect("a zone");
        kernel.walkers().any(|walker| walker.state.id == id)
    };
    [WEST, EAST].iter().find(has).copied()
}

/// Waits until it has come to `zone`.
fn wait_for(game: &mut Game, id: EntityId, zone: ZoneId) {
    for _ in 0..60 * SECOND {
        if zone_of(game, id) == Some(zone) {
            return;
        }
        game.wait(1);
    }
    panic!("{id:?} never came");
}

/// One character that the east made, once the player has hit it just before it leaves for the west. Gives the hit too.
fn hit_in_the_east(game: &mut Game) -> (EntityId, MustArrive) {
    let mut tap = Tap::on(game, EAST);
    let mut id = None;
    for _ in 0..60 * SECOND {
        let seen = game.characters().into_values();
        let mut near = seen
            .filter(|state| state.velocity.x < 0.0 && (-68.0..-50.0).contains(&state.position.x));
        let aim = near.find(|state| zone_of(game, state.id) == Some(EAST));
        id = id.or(aim.map(|state| state.id));
        game.tick(aim.map(|state| state.position));
        let hit = tap
            .heard()
            .into_iter()
            .find(|one| matches!(one, MustArrive::Hit(_)));
        if let (Some(id), Some(hit)) = (id, hit) {
            game.wait(5);
            return (id, hit);
        }
    }
    panic!("no hit");
}

/// `broken-forgets-who-left` of `proofs/hit`. The zone that has it by then must take the hit.
#[test]
fn a_zone_does_not_answer_for_whoever_left() {
    let mut game = Game::new(1, Faults::NONE, [0, 1], None);
    let (id, hit) = hit_in_the_east(&mut game);
    wait_for(&mut game, id, WEST);
    assert!(!Tap::is_answered(&mut game, hit.clone()), "it left");
    // It is too old by then to take health, wherever it goes.
    game.wait(10 * SECOND);
    if zone_of(&game, id) == Some(WEST) {
        assert!(Tap::is_answered(&mut game, hit), "nobody answers for ever");
    }
}

/// `broken-list-left-behind` of `proofs/hit`.
#[test]
fn a_late_copy_of_a_shot_does_not_count_in_the_next_zone() {
    let mut game = Game::new(1, Faults::NONE, [0, 1], None);
    let (id, hit) = hit_in_the_east(&mut game);
    wait_for(&mut game, id, WEST);
    let before = game.characters()[&id].health;
    let MustArrive::Hit(mut edge) = hit else {
        panic!("a hit");
    };
    edge.to = WEST;
    // Still from the west, as the first time.
    assert!(Tap::is_answered(&mut game, MustArrive::Hit(edge)));
    assert_eq!(game.characters()[&id].health, before);
}

/// `broken-no-marker` of `proofs/handover`.
#[test]
fn a_late_handover_does_not_bring_back_whoever_died() {
    let mut game = Game::new(1, Faults::NONE, [1, 0], None);
    game.harm = 100;
    game.start(WEST);
    let mut tap = Tap::on(&game, EAST);
    let id = *game.characters().keys().next().expect("one");
    wait_for(&mut game, id, EAST);
    let mut heard = tap.heard().into_iter();
    let handover = heard.find(|one| matches!(one, MustArrive::Handover(_)));
    for _ in 0..60 * SECOND {
        let all = game.characters();
        let aim = all.get(&id).filter(|state| state.position.x.abs() < 60.0);
        game.tick(aim.map(|state| state.position));
        if game.hits.contains_key(&id) {
            break;
        }
    }
    // Its body lies there for a while.
    game.wait(30 * SECOND);
    assert!(!game.characters().contains_key(&id), "it still lives");
    assert!(Tap::is_answered(&mut game, handover.expect("a handover")));
    for _ in 0..5 * SECOND {
        game.wait(1);
        assert!(!game.characters().contains_key(&id), "it came back");
    }
}

/// `LoseSaveReply` of `proofs/handover`: the store has written it for this zone, but the zone never heard.
#[test]
fn whoever_the_store_has_for_a_zone_comes_there() {
    let mut game = Game::new(1, Faults::NONE, [1, 0], None);
    let id = *game.characters().keys().next().expect("one");
    let lost = Passer {
        seed: 3,
        lived: Record::default().with(1, &40_u16).with(2, &0_u16),
        position: Vec3::new(50.0, 0.0, 0.0),
        velocity: Vec3::default(),
        heading: 0.0,
        stance: StanceId(40),
        health: Health::FULL,
        taken: worldsim_zone_server::Taken::default(),
        errands: worldsim_zone_server::Errands::default(),
    };
    let record = worldsim_snapshots::Record {
        zone: EAST,
        epoch: Epoch(2),
        state: lost.encode(),
    };
    let entity = id;
    game.write(entity, record);
    wait_for(&mut game, id, EAST);
    assert_eq!(game.characters()[&id].stance.0, 40);
}

/// The clocks of two zones are never quite the same, and whoever watches both must not see it twice.
#[test]
fn nobody_shows_twice_in_one_tick() {
    let mut game = Game::new(1, Faults::NONE, [6, 6], None);
    game.ahead = [7, 0];
    for zone in [WEST, EAST] {
        game.start(zone);
    }
    let mut last = BTreeMap::new();
    let mut crossed = 0;
    for _ in 0..40 * SECOND {
        game.wait(1);
        for (number, zone) in game.zones.iter().enumerate() {
            let (_, kernel) = zone.as_ref().expect("a zone");
            for walker in kernel.walkers().filter(|one| one.controlled.is_none()) {
                let now = (number, Simulation::tick(kernel));
                let before = last.insert(walker.state.id, now);
                if let Some((zone, tick)) = before
                    && zone != number
                {
                    crossed += 1;
                    assert!(
                        tick < now.1,
                        "{:?}: {tick:?}, then {now:?}",
                        walker.state.id
                    );
                }
            }
        }
    }
    assert!(crossed > 20, "{crossed}");
}

/// The store took it for the east, but the answer was lost. The clock of the west is ahead.
#[test]
fn nobody_shows_twice_when_an_answer_of_the_store_is_lost() {
    let mut game = Game::new(1, Faults::NONE, [1, 0], None);
    game.ahead = [7, 0];
    for zone in [WEST, EAST] {
        game.start(zone);
    }
    let id = *game.characters().keys().next().expect("one");
    let mut last = game.characters()[&id];
    while let Some(&state) = game.characters().get(&id) {
        last = state;
        game.wait(1);
    }
    let shown = game.now + game.ahead[0];
    let passer = Passer {
        seed: 0,
        lived: Record::default().with(1, &last.stance.0).with(2, &0_u16),
        position: last.position,
        velocity: last.velocity,
        heading: last.heading,
        stance: last.stance,
        health: last.health,
        taken: worldsim_zone_server::Taken::default(),
        errands: worldsim_zone_server::Errands::default(),
    };
    let record = worldsim_snapshots::Record {
        zone: EAST,
        epoch: Epoch(2),
        state: passer.encode(),
    };
    game.write(id, record);
    wait_for(&mut game, id, EAST);
    assert!(game.now > shown, "in the west until {shown}: {}", game.now);
}

#[test]
fn a_record_comes_back_from_its_bytes() {
    let list = vec![Value::Text("a".to_owned()), Value::Number(u64::MAX)];
    let inner = Record::default().with(7, &true).with(9, &-0.5_f32);
    let mut lived = Record::default().with(1, &inner).with(2, &Tick(3));
    lived.0.insert(4, Value::List(list));
    lived.0.insert(5, Value::List(Vec::new()));
    let passer = Passer {
        seed: u64::MAX,
        lived,
        position: Vec3::new(1.0, -2.0, 3.5),
        velocity: Vec3::new(0.5, 0.0, 0.0),
        heading: 1.5,
        stance: StanceId(3),
        health: Health::new(42).expect("a health"),
        taken: worldsim_zone_server::Taken::default(),
        errands: worldsim_zone_server::Errands::default(),
    };
    assert_eq!(Passer::decode(&passer.encode()), Some(passer));
    assert_eq!(Passer::decode(&[]), None);
}
