//! Shots from one zone at whoever is in another, on a bus that loses, repeats and delays messages (`proofs/hit`).

#![allow(
    clippy::expect_used,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;

use std::time::Duration;

use common::still_world;
use worldsim_bus::{Faults, MemoryNetwork, MemoryZoneBus, Place, ZoneBus, ZoneNews};
use worldsim_core::{
    Ability, Character, EntityId, EntityState, Go, KindId, Order, Sense, Shot, ShotNumber, Shots,
    Signs, StanceId, TICKS_PER_SECOND, Tick, Universe, Vec3, Wish, ZoneId,
};
use worldsim_snapshots::{Epoch, MemorySnapshots, MemoryStore, Question, Record, Store};
use worldsim_world_messages::Timestamp;
use worldsim_zone_server::{Body, Border, Input, Kernel, Simulation};
use worldsim_zones::ZoneLayout;

const WEST: ZoneId = ZoneId(0);
const EAST: ZoneId = ZoneId(1);
const SHOOTER: EntityId = EntityId(1);
const TARGET: EntityId = EntityId(2);
const FIRST: u64 = 1000;
const NOTICED: StanceId = StanceId(9);
const BAD: Faults = Faults {
    lost: 20,
    repeated: 20,
    longest_delay: 4,
};

/// The line goes from south to north through the origin.
struct Halves;

impl ZoneLayout for Halves {
    fn owner(&self, position: Vec3) -> ZoneId {
        if position.x < 0.0 { WEST } else { EAST }
    }

    fn neighbors(&self, zone: ZoneId) -> Vec<ZoneId> {
        vec![if zone == WEST { EAST } else { WEST }]
    }
}

/// Everyone has a weapon that takes one hundredth of a health.
struct Pins;

impl Universe for Pins {
    fn player(&self) -> KindId {
        KindId(1)
    }

    fn player_stance(&self, _: StanceId) -> StanceId {
        StanceId(0)
    }

    fn ability(&self, _: &EntityState) -> Option<Ability> {
        Some(Ability {
            range: 200.0,
            harm: 1,
            cooldown: 2,
            stance: StanceId(1),
        })
    }

    fn character(&self, _: u64) -> Box<dyn Character> {
        Box::new(Witness(false))
    }

    fn signs(&self, state: &EntityState) -> Signs {
        let seen = if state.id.0 < 100 { 50.0 } else { 0.0 };
        Signs { seen, heard: 0.0 }
    }
}

/// Stands there, and shows that it noticed a player.
struct Witness(bool);

impl Character for Witness {
    fn kind(&self) -> KindId {
        KindId(2)
    }

    fn notice(&mut self, _: Tick, _: &EntityState, _: &EntityState, _: Sense) {
        self.0 = true;
    }

    fn think(&mut self, _: Tick, _: &EntityState) -> Order {
        Order {
            go: Go::Stay,
            speed: 0.0,
            stance: if self.0 { NOTICED } else { StanceId(0) },
            wary: true,
        }
    }
}

fn runner() -> Body {
    Body::new(0.4, 1.8, 40.0).expect("a body")
}

fn kernel(loaded: Tick, start: Vec3, characters: usize) -> Simulation {
    let mut world = still_world(&[]);
    world.start = start;
    Simulation::new(world, runner(), loaded).inhabited(Box::new(Pins), characters)
}

type Zone = (Border<MemoryZoneBus, MemoryStore>, Simulation);

struct Game {
    now: u64,
    bus: MemoryNetwork,
    snapshots: MemorySnapshots,
    zones: [Option<Zone>; 2],
    wishes: [Wish; 2],
    fired: u32,
    /// The hits on the target that took health away, in either zone.
    hits: u32,
}

impl Game {
    /// The two players stand where they are told, each in the zone that owns its place.
    fn new(seed: u64, faults: Faults, places: [Vec3; 2]) -> Self {
        let mut game = Self {
            now: FIRST,
            bus: MemoryNetwork::new(seed, faults, Timestamp(0)),
            snapshots: MemorySnapshots::default(),
            zones: [None, None],
            wishes: [Wish::STAY; 2],
            fired: 0,
            hits: 0,
        };
        let mut store = game.snapshots.store();
        let mut nowhere = kernel(Tick(FIRST), Vec3::default(), 0);
        for (entity, place) in [SHOOTER, TARGET].into_iter().zip(places) {
            nowhere.enter(&game.input(entity, Shots::NONE), place);
            let traveller = nowhere.traveller(entity).expect("it has just entered");
            let record = Record {
                zone: Halves.owner(place),
                epoch: Epoch::FIRST,
                state: traveller.encode(),
            };
            store.ask(Question::Take { entity, record });
        }
        game.snapshots.advance(Duration::ZERO);
        game.start(WEST, 0);
        game.start(EAST, 0);
        game
    }

    fn start(&mut self, zone: ZoneId, characters: usize) {
        let bus = self.bus.zone(Place::Zone(zone));
        let store = self.snapshots.store();
        let border = Border::new(zone, Box::new(Halves), Vec3::default(), bus, store);
        let start = Vec3::new(if zone == WEST { -20.0 } else { 20.0 }, 0.0, 0.0);
        let kernel = kernel(Tick(self.now), start, characters);
        self.zones[zone.0 as usize] = Some((border, kernel));
    }

    fn input(&self, entity: EntityId, shots: Shots) -> Input {
        Input {
            entity,
            connection: 1,
            sequence: u32::try_from(self.now).expect("a short game"),
            seen: Tick(self.now),
            wish: self.wishes[usize::from(entity == TARGET)],
            shots,
            board: None,
            motion: None,
        }
    }

    fn state(&self, entity: EntityId) -> Option<EntityState> {
        let mut states = self
            .zones
            .iter()
            .flatten()
            .flat_map(|(_, kernel)| kernel.walkers())
            .map(|walker| walker.state)
            .filter(|state| state.id == entity);
        let state = states.next();
        assert!(states.next().is_none(), "{entity:?} is in both zones");
        state
    }

    fn health(&self) -> u32 {
        let state = self.state(TARGET).expect("the target");
        state.health.percent().into()
    }

    /// One tick. The shooter fires at `aim`, where it sees someone now.
    fn tick(&mut self, aim: Option<Vec3>) {
        let shots = aim.map(|at| {
            self.fired += 1;
            Shot {
                number: ShotNumber(self.fired),
                seen: Tick(self.now),
                at: Vec3::new(at.x, at.y, at.z + 1.0),
            }
        });
        let shots = Shots::new(shots).expect("one shot");
        let inputs = [self.input(SHOOTER, shots), self.input(TARGET, Shots::NONE)];
        self.now += 1;
        let tick = u32::try_from(self.now).expect("a short game");
        self.snapshots.advance(Duration::from_millis(50) * tick);
        self.bus.advance(Timestamp(0));
        for (border, kernel) in self.zones.iter_mut().flatten() {
            let mut inputs = inputs.to_vec();
            border.before(kernel, Tick(self.now), &mut inputs);
            Kernel::step(kernel, Tick(self.now), &inputs);
            let harms = kernel.harms().iter();
            let count = harms.filter(|harm| harm.target == TARGET).count();
            self.hits += u32::try_from(count).expect("small");
            border.after(kernel);
        }
    }

    fn wait(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.tick(None);
        }
    }

    /// The target runs to and fro over the line, and the shooter aims at where it was four ticks ago, which it still sees.
    fn run(&mut self, ticks: u64, mut each: impl FnMut(&mut Self)) {
        for number in 0..ticks {
            if let Some(state) = self.state(TARGET) {
                let x = state.position.x;
                if x.abs() > 100.0 || self.wishes[1] == Wish::STAY {
                    let east = if x < 0.0 { 1.0 } else { -1.0 };
                    self.wishes[1] = Wish::new(east, 0.0).expect("a wish");
                }
            }
            let target = self.state(TARGET).filter(|_| number % 25 == 0);
            let aim = target.filter(|_| self.state(SHOOTER).is_some());
            self.tick(aim.map(|state| state.position));
            each(self);
        }
    }
}

fn at(x: f32) -> Vec3 {
    Vec3::new(x, 0.0, 0.0)
}

#[test]
fn a_shot_across_the_line_counts_once() {
    let mut hits = 0;
    for seed in 0..30 {
        let mut game = Game::new(seed, BAD, [at(-20.0), at(15.0)]);
        game.wait(20);
        for shot in 1..=20 {
            game.tick(Some(at(15.0)));
            game.wait(10);
            assert!(game.health() >= 100 - shot, "seed {seed}");
        }
        // Each message is lost once in five times, and leaves again.
        game.wait(200);
        assert_eq!(game.health(), 100 - game.hits, "seed {seed}");
        hits += game.hits;
    }
    // A shot misses when every picture of the last ticks was lost or late.
    assert!(hits > 595, "{hits} of 600");
}

#[test]
fn a_shot_beside_whoever_is_across_the_line_misses() {
    let mut game = Game::new(1, Faults::NONE, [at(-20.0), at(15.0)]);
    game.wait(20);
    game.tick(Some(Vec3::new(15.0, 3.0, 0.0)));
    game.wait(20);
    assert_eq!(game.hits, 0, "it went beside the target");
}

/// The target leaves its zone while hits are on their way to it.
#[test]
fn a_shot_at_whoever_changes_zone_counts_once() {
    for seed in 0..20 {
        let mut game = Game::new(seed, BAD, [at(-30.0), at(20.0)]);
        game.wait(20);
        game.run(60 * TICKS_PER_SECOND, |_| {});
        game.wait(200);
        assert!(game.fired > 40, "{} shots", game.fired);
        assert_eq!(game.hits, 100 - game.health(), "seed {seed}");
        // The picture of a runner is not always there when messages get lost, and then the shot misses.
        assert!(
            game.hits * 10 >= game.fired * 9,
            "{} of {}",
            game.hits,
            game.fired
        );
    }
}

/// Servers die, and the target goes back to its last save. Then too, no shot counts twice.
#[test]
fn a_shot_never_counts_twice_when_servers_die() {
    for seed in 0..20 {
        let mut game = Game::new(seed, BAD, [at(-30.0), at(20.0)]);
        game.wait(20);
        let mut dies = 100 + seed * 7;
        game.run(60 * TICKS_PER_SECOND, |game| {
            assert!(
                game.state(TARGET).is_none() || game.health() >= 100 - game.fired.min(100),
                "seed {seed}"
            );
            dies -= 1;
            if dies == 0 {
                dies = 150 + seed * 11;
                let zone = if game.now % 2 == 0 { WEST } else { EAST };
                game.zones[zone.0 as usize] = None;
                game.start(zone, 0);
            }
        });
        // Once they are all up again, each shot counts.
        game.wishes[1] = Wish::STAY;
        game.wait(200);
        let (before, place) = (game.health(), game.state(TARGET).expect("a target"));
        for _ in 0..5 {
            game.tick(Some(place.position));
            game.wait(10);
        }
        game.wait(200);
        assert_eq!(game.health(), before - 5, "seed {seed}");
    }
}

/// `broken-list-not-saved` of `proofs/hit`: a message that was repeated comes after the server has died.
#[test]
fn a_late_copy_of_a_shot_does_not_count_on_a_new_server() {
    let mut game = Game::new(1, Faults::NONE, [at(-20.0), at(15.0)]);
    game.wait(20);
    let mut copies = game.bus.zone(Place::Zone(EAST));
    game.tick(Some(at(15.0)));
    // It is saved every 2.5 s, and a hit takes health for 5 s.
    game.wait(60);
    assert_eq!(game.health(), 99);
    let hit = std::iter::from_fn(|| copies.receive()).find_map(|news| match news {
        ZoneNews::MustArrive { message, .. } => Some(message),
        ZoneNews::Passing(_) | ZoneNews::Acknowledged(_) => None,
    });
    let hit = hit.expect("a hit");
    game.zones[1] = None;
    game.start(EAST, 0);
    game.wait(5);
    let mut late = game.bus.zone(Place::Zone(ZoneId(9)));
    late.send_until_acknowledged(hit).expect("a small message");
    game.wait(5);
    assert!(late.receive().is_some(), "it is answered");
    assert_eq!(game.health(), 99);
}

#[test]
fn a_character_across_the_line_is_hit_and_notices() {
    let mut game = Game::new(3, BAD, [at(-20.0), at(-60.0)]);
    game.start(EAST, 40);
    game.wait(60);
    let characters = |game: &Game| -> Vec<EntityState> {
        let (_, east) = game.zones[1].as_ref().expect("a zone");
        let characters = east.walkers().filter(|one| one.controlled.is_none());
        characters.map(|one| one.state).collect()
    };
    let far = |state: &EntityState| {
        let to = |x: f32| (state.position.x - x).hypot(state.position.y);
        to(-20.0).min(to(-60.0))
    };
    let before = characters(&game);
    for state in &before {
        assert_eq!(state.stance == NOTICED, far(state) < 50.0, "{state:?}");
    }
    let nearest = before.iter().min_by(|a, b| far(a).total_cmp(&far(b)));
    let nearest = nearest.expect("a character");
    game.tick(Some(nearest.position));
    game.wait(100);
    let mut after = characters(&game).into_iter();
    let after = after.find(|state| state.id == nearest.id);
    assert_eq!(after.expect("the same").health.percent(), 99);
}

/// Each zone tells of its own, so the pictures of one tick do not all come at once.
#[test]
fn a_picture_that_lacks_one_zone_hides_nobody() {
    let mut here = kernel(Tick(FIRST), Vec3::default(), 0);
    let shooter = |tick: u64, aim: Option<Vec3>| {
        let shot = aim.map(|at| Shot {
            number: ShotNumber(1),
            seen: Tick(tick),
            at,
        });
        Input {
            entity: SHOOTER,
            connection: 1,
            sequence: u32::try_from(tick).expect("a short game"),
            seen: Tick(tick),
            wish: Wish::STAY,
            shots: Shots::new(shot).expect("one shot"),
            board: None,
            motion: None,
        }
    };
    here.enter(&shooter(FIRST, None), at(-20.0));
    let own = here.walkers().next().expect("the shooter").state;
    let shown = |id: u64, position: Vec3| EntityState {
        id: EntityId(id),
        position,
        ..own
    };
    // From one zone in the first tick, and from another one in the second.
    here.show(Tick(FIRST), &[shown(TARGET.0, at(15.0))]);
    Kernel::step(&mut here, Tick(FIRST + 1), &[shooter(FIRST, None)]);
    here.show(Tick(FIRST + 1), &[shown(3, at(-50.0))]);
    let aim = Vec3::new(15.0, 0.0, 1.0);
    Kernel::step(&mut here, Tick(FIRST + 2), &[shooter(FIRST + 1, Some(aim))]);
    let hit: Vec<EntityId> = here.take_blows().iter().map(|blow| blow.target).collect();
    assert_eq!(hit, [TARGET]);
}
