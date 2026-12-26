#![allow(
    clippy::expect_used,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;

use std::sync::{Arc, Mutex};

use common::{Block, still_world, walker};
use worldsim_core::{
    Ability, Character, Description, EntityId, EntityState, Go, KindId, LookId, Order, Sense,
    Shots, Signs, StanceId, Tick, Universe, Vec3, Wish,
};
use worldsim_zone_server::{FIRST_CHARACTER, Input, Simulation};

const PLAYER: KindId = KindId(1);
const CHARACTER: KindId = KindId(2);
const PLAIN: u16 = 1;
const RED: u16 = 2;
const RED_BEACON: u16 = 3;
const RED_NOISY: u16 = 4;
const SHINY: u16 = 5;

const RED_PLAYER: Description = Description {
    kind: PLAYER,
    look: LookId(RED),
};
const RED_CHARACTER: Description = Description {
    kind: CHARACTER,
    look: LookId(RED),
};

type Log = Arc<Mutex<Vec<(EntityId, EntityId, Sense)>>>;

#[derive(Clone)]
struct Crowd {
    seeks: Option<Description>,
    wary: bool,
    log: Log,
    looks_asked: Arc<Mutex<usize>>,
}

impl Universe for Crowd {
    fn ability(&self, _: &EntityState) -> Option<Ability> {
        None
    }

    fn player(&self) -> KindId {
        PLAYER
    }

    fn player_stance(&self, wished: StanceId) -> StanceId {
        wished
    }

    fn character(&self, _: u64) -> Box<dyn Character> {
        Box::new(Watcher(self.clone()))
    }

    fn signs(&self, state: &EntityState) -> Signs {
        let (seen, heard) = match state.stance.0 {
            RED_BEACON => (100.0, 0.0),
            RED_NOISY => (30.0, 20.0),
            SHINY => (40.0, 0.0),
            _ => (0.0, 0.0),
        };
        Signs { seen, heard }
    }

    fn look(&self, state: &EntityState) -> LookId {
        *self.looks_asked.lock().expect("one thread") += 1;
        LookId(match state.stance.0 {
            RED_BEACON | RED_NOISY => RED,
            stance => stance,
        })
    }
}

struct Watcher(Crowd);

impl Character for Watcher {
    fn kind(&self) -> KindId {
        CHARACTER
    }

    fn notice(&mut self, _: Tick, own: &EntityState, other: &EntityState, sense: Sense) {
        let mut log = self.0.log.lock().expect("one thread");
        log.push((own.id, other.id, sense));
    }

    fn think(&mut self, _: Tick, _: &EntityState) -> Order {
        Order {
            go: Go::Stay,
            speed: 0.0,
            stance: StanceId(RED),
            wary: self.0.wary,
        }
    }

    fn seeks(&self) -> Option<Description> {
        self.0.seeks
    }
}

struct Placed {
    ahead: f32,
    left: f32,
    stance: u16,
}

fn ahead(ahead: f32, stance: u16) -> Placed {
    Placed {
        ahead,
        left: 0.0,
        stance,
    }
}

fn open(crowd: &Crowd, blocks: &[Block], characters: usize) -> Simulation {
    Simulation::new(still_world(blocks), walker(), Tick(0))
        .inhabited(Box::new(crowd.clone()), characters)
}

fn first_character(simulation: &Simulation) -> EntityState {
    let walker = simulation
        .walkers()
        .find(|walker| walker.controlled.is_none());
    walker.expect("a character").state
}

fn beside(own: &EntityState, ahead: f32, left: f32) -> Vec3 {
    let (sin, cos) = own.heading.sin_cos();
    Vec3::new(
        own.position.x + ahead * cos - left * sin,
        own.position.y + ahead * sin + left * cos,
        own.position.z,
    )
}

fn one_look(
    seeks: Option<Description>,
    wary: bool,
    blocks: impl Fn(&EntityState) -> Vec<Block>,
    placed: &[Placed],
) -> Vec<(u64, Sense)> {
    let crowd = Crowd {
        seeks,
        wary,
        log: Log::default(),
        looks_asked: Arc::default(),
    };
    let own = first_character(&open(&crowd, &[], 1));
    let mut simulation = open(&crowd, &blocks(&own), 1);
    assert_eq!(
        first_character(&simulation),
        own,
        "the walls must not move it"
    );
    let inputs: Vec<Input> = (1..)
        .zip(placed)
        .map(|(entity, placed)| Input {
            entity: EntityId(entity),
            connection: 1,
            sequence: 1,
            seen: Tick(0),
            wish: Wish::STAY.with_stance(StanceId(placed.stance)),
            shots: Shots::default(),
            board: None,
            motion: None,
        })
        .collect();
    for (input, placed) in inputs.iter().zip(placed) {
        simulation.enter(input, beside(&own, placed.ahead, placed.left));
    }
    // The first turn makes it wary, if it is, and the second one is the look.
    for tick in 1..=8 {
        if tick == 5 {
            crowd.log.lock().expect("one thread").clear();
        }
        simulation.step(Tick(tick), &[]);
    }
    let mut noticed: Vec<(u64, Sense)> = crowd
        .log
        .lock()
        .expect("one thread")
        .iter()
        .map(|&(_, other, sense)| (other.0, sense))
        .collect();
    noticed.sort_by_key(|&(other, _)| other);
    noticed
}

fn nothing(_: &EntityState) -> Vec<Block> {
    Vec::new()
}

#[test]
fn a_plain_entity_is_noticed_by_its_look_up_to_40_meters() {
    let placed = [ahead(39.0, RED), ahead(41.0, RED), ahead(10.0, PLAIN)];
    assert_eq!(
        one_look(Some(RED_PLAYER), false, nothing, &placed),
        [(1, Sense::Sight)]
    );
    assert_eq!(one_look(None, false, nothing, &placed), []);
}

#[test]
fn a_wall_hides_the_sought() {
    let wall = |own: &EntityState| {
        let middle = beside(own, 6.0, 0.0);
        vec![Block::new((middle.x, middle.y), (0.5, 4.0), own.heading)]
    };
    assert_eq!(
        one_look(Some(RED_PLAYER), false, wall, &[ahead(12.0, RED)]),
        []
    );
}

#[test]
fn the_sought_behind_are_only_seen_by_who_is_wary() {
    let behind = [ahead(-10.0, RED)];
    assert_eq!(one_look(Some(RED_PLAYER), false, nothing, &behind), []);
    assert_eq!(
        one_look(Some(RED_PLAYER), true, nothing, &behind),
        [(1, Sense::Sight)]
    );
}

#[test]
fn the_sought_take_the_rays_first() {
    let beside = |ahead, left| Placed {
        ahead,
        left,
        stance: SHINY,
    };
    let placed = [
        beside(5.0, -2.0),
        beside(5.0, -1.0),
        beside(5.0, 1.0),
        beside(5.0, 2.0),
        ahead(30.0, RED),
    ];
    let seen = |seeks| {
        let noticed = one_look(seeks, false, nothing, &placed);
        noticed.iter().map(|&(other, _)| other).collect::<Vec<_>>()
    };
    assert_eq!(seen(None), [1, 2, 3, 4]);
    let seeking = seen(Some(RED_PLAYER));
    assert_eq!(seeking.len(), 4);
    assert!(seeking.contains(&5), "{seeking:?}");
}

#[test]
fn a_crowd_that_fits_leaves_rays_for_the_others() {
    let mut placed: Vec<Placed> = (0..8)
        .map(|number: u8| Placed {
            ahead: 3.0,
            left: f32::from(number) * 0.5 - 1.75,
            stance: RED,
        })
        .collect();
    placed.push(ahead(30.0, SHINY));
    let noticed = one_look(Some(RED_PLAYER), false, nothing, &placed);
    assert_eq!(noticed.len(), 4, "{noticed:?}");
    assert!(noticed.contains(&(9, Sense::Sight)), "{noticed:?}");
}

#[test]
fn the_same_look_on_another_kind_does_not_fit() {
    let placed = [ahead(10.0, RED)];
    assert_eq!(one_look(Some(RED_CHARACTER), false, nothing, &placed), []);
}

#[test]
fn a_sought_entity_with_signs_is_noticed_once() {
    let cases = [
        (ahead(10.0, RED_BEACON), Some(Sense::Sight)),
        (ahead(60.0, RED_BEACON), Some(Sense::Sight)),
        (ahead(150.0, RED_BEACON), None),
        (ahead(15.0, RED_NOISY), Some(Sense::Sight)),
        (ahead(35.0, RED_NOISY), Some(Sense::Sight)),
        (ahead(-15.0, RED_NOISY), Some(Sense::Hearing)),
        (ahead(-35.0, RED_NOISY), None),
    ];
    for (placed, expected) in cases {
        let (distance, stance) = (placed.ahead, placed.stance);
        let noticed = one_look(Some(RED_PLAYER), false, nothing, &[placed]);
        let expected: Vec<_> = expected.map(|sense| (1, sense)).into_iter().collect();
        assert_eq!(noticed, expected, "stance {stance} at {distance} m");
    }
}

#[test]
fn a_seeker_never_notices_itself() {
    let crowd = Crowd {
        seeks: Some(RED_CHARACTER),
        wary: true,
        log: Log::default(),
        looks_asked: Arc::default(),
    };
    let mut simulation = open(&crowd, &[], 40);
    for tick in 1..=8 {
        simulation.step(Tick(tick), &[]);
    }
    let log = crowd.log.lock().expect("one thread");
    assert!(log.iter().any(|(_, other, _)| other.0 >= FIRST_CHARACTER));
    assert!(log.iter().all(|(own, other, _)| own != other));
}

#[test]
fn no_look_is_asked_for_while_nobody_seeks() {
    let crowd = Crowd {
        seeks: None,
        wary: false,
        log: Log::default(),
        looks_asked: Arc::default(),
    };
    let mut simulation = open(&crowd, &[], 40);
    for tick in 1..=8 {
        simulation.step(Tick(tick), &[]);
    }
    assert_eq!(*crowd.looks_asked.lock().expect("one thread"), 0);
}

#[test]
fn whoever_seeks_looks_five_times_a_second_far_from_every_player() {
    let crowd = Crowd {
        seeks: Some(RED_CHARACTER),
        wary: true,
        log: Log::default(),
        looks_asked: Arc::default(),
    };
    let mut simulation = open(&crowd, &[], 60);
    // The first turn gives them the stance that they seek.
    for tick in 1..=50 {
        if tick == 11 {
            crowd.log.lock().expect("one thread").clear();
        }
        simulation.step(Tick(tick), &[]);
    }
    let log = crowd.log.lock().expect("one thread");
    let mut looks = std::collections::BTreeMap::new();
    for (own, other, _) in log.iter() {
        *looks.entry((own, other)).or_insert(0) += 1;
    }
    assert_eq!(looks.values().max(), Some(&10));
}
