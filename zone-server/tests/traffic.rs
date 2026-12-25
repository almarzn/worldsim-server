//! What goes along the lanes. Whatever drives, nothing overlaps, everyone gets somewhere and people are stopped for:
//! those tests run on each of [`BOTH`]. The others are about how [`Following`] follows, gives way and brakes.

#![allow(
    clippy::expect_used,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;
#[path = "common/grid.rs"]
mod grid;
#[path = "common/shapes.rs"]
mod shapes;

use std::{
    collections::BTreeMap,
    f32::consts::TAU,
    num::NonZeroUsize,
    sync::atomic::{AtomicUsize, Ordering},
};

use common::walker;
use grid::{Roads, STREET, TOP_SPEED, WIDTH, flat, length_of};
use shapes::{fork, ring, street, two_rings};
use worldsim_core::{
    Ability, Character, EntityId, EntityState, KindId, Ride, Shots, Signs, StanceId, Tick, Traffic,
    Universe, Vec3, Wish,
};
use worldsim_navigation::{Lanes, Way};
use worldsim_urban_rules::Urban;
use worldsim_zone_server::{
    Blocks, FIRST_CHARACTER, FIRST_RIDE, Following, Input, Simulation, load_world,
};

const SECOND: usize = 20;

/// One way to drive.
#[derive(Clone, Copy, Debug)]
struct Driving {
    build: fn(&dyn Universe, Lanes, usize, Vec3) -> Box<dyn Traffic>,
    /// Whether it may be held to braking gently.
    brakes_gently: bool,
}

const FOLLOWING: Driving = Driving {
    build: |universe, lanes, rides, start| Box::new(Following::new(universe, lanes, rides, start)),
    brakes_gently: true,
};
const BLOCKS: Driving = Driving {
    build: |universe, lanes, rides, start| Box::new(Blocks::new(universe, lanes, rides, start)),
    brakes_gently: false,
};
const BOTH: [Driving; 2] = [FOLLOWING, BLOCKS];

/// A simulation where `driving` drives, built as a universe with its own driving would.
fn driven(driving: Driving, lanes: Lanes, rides: usize) -> Simulation {
    let world = load_world("test", walker()).expect("the test world");
    let traffic = (driving.build)(&Roads, lanes, rides, world.start);
    Simulation::new(world, walker(), Tick(0))
        .inhabited(Box::new(Roads), 0)
        .driven_by(traffic)
}

/// As the zone server does it by itself: with [`Following`].
fn simulation(lanes: Lanes, rides: usize) -> Simulation {
    let world = load_world("test", walker()).expect("the test world");
    Simulation::new(world, walker(), Tick(0))
        .inhabited(Box::new(Roads), 0)
        .with_traffic(lanes, rides)
}

fn rides(simulation: &Simulation) -> Vec<EntityState> {
    simulation
        .walkers()
        .map(|walker| walker.state)
        .filter(|state| state.id.0 >= FIRST_RIDE)
        .collect()
}

fn speed(state: &EntityState) -> f32 {
    state.velocity.x.hypot(state.velocity.y)
}

fn apart(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// Whether the boxes of two rides overlap: no side of either has all of the other past it.
fn overlap(one: &EntityState, other: &EntityState) -> bool {
    if apart(one.position, other.position) > 6.0 {
        return false;
    }
    let corners = |state: &EntityState| {
        let (sin, cos) = state.heading.sin_cos();
        let (long, wide) = (length_of(state.kind) / 2.0, WIDTH / 2.0);
        [(long, wide), (-long, wide), (-long, -wide), (long, -wide)].map(|(x, y)| {
            (
                state.position.x + x * cos - y * sin,
                state.position.y + x * sin + y * cos,
            )
        })
    };
    let (a, b) = (corners(one), corners(other));
    [one.heading, other.heading]
        .into_iter()
        .flat_map(|heading| [heading, heading + TAU / 4.0])
        .all(|axis| {
            let (sin, cos) = axis.sin_cos();
            let span = |corners: &[(f32, f32); 4]| {
                corners
                    .iter()
                    .map(|(x, y)| x * cos + y * sin)
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), v| {
                        (low.min(v), high.max(v))
                    })
            };
            let (a, b) = (span(&a), span(&b));
            a.0 < b.1 && b.0 < a.1
        })
}

fn assert_apart(states: &[EntityState], when: usize) {
    let mut cells: BTreeMap<(i32, i32), Vec<&EntityState>> = BTreeMap::new();
    for state in states {
        #[expect(clippy::cast_possible_truncation, reason = "small")]
        let (x, y) = (
            (state.position.x / 8.0).floor() as i32,
            (state.position.y / 8.0).floor() as i32,
        );
        for near in (x - 1..=x + 1).flat_map(|x| (y - 1..=y + 1).map(move |y| (x, y))) {
            for other in cells.get(&near).into_iter().flatten() {
                assert!(
                    !overlap(state, other),
                    "tick {when}: {state:?} and {other:?}"
                );
            }
        }
        cells.entry((x, y)).or_default().push(state);
    }
}

/// Runs, and checks after every tick that nothing overlaps, is too fast, brakes too hard, turns at once, or waits
/// for too long. Returns how far each one went.
fn watch(simulation: &mut Simulation, ticks: usize, most: f32) -> Vec<f32> {
    watch_as(FOLLOWING, simulation, ticks, most)
}

/// [`watch`], which holds only those that brake gently to it.
fn watch_as(driving: Driving, simulation: &mut Simulation, ticks: usize, most: f32) -> Vec<f32> {
    let mut before = rides(simulation);
    let mut gone = vec![0.0; before.len()];
    let mut still = vec![0_usize; before.len()];
    assert_apart(&before, 0);
    for tick in 1..=ticks {
        simulation.step(Tick(0), &[]);
        let now = rides(simulation);
        assert_apart(&now, tick);
        for (number, (was, is)) in before.iter().zip(&now).enumerate() {
            assert!(speed(is) <= most + 0.2, "tick {tick}: {is:?}");
            // In curves, the middle of a ride goes a little less fast than its front.
            let lost = speed(was) - speed(is);
            assert!(
                !driving.brakes_gently || lost <= 8.0 / 20.0 + 0.3,
                "tick {tick}: lost {lost} m/s, {is:?}"
            );
            let turned = (is.heading - was.heading)
                .sin()
                .atan2((is.heading - was.heading).cos());
            assert!(turned.abs() < 0.3, "tick {tick}: {turned} rad, {is:?}");
            gone[number] += apart(was.position, is.position);
            still[number] = if speed(is) < 0.1 {
                still[number] + 1
            } else {
                0
            };
            assert!(
                still[number] <= 60 * SECOND,
                "tick {tick}: waited for 60 s, {is:?}"
            );
        }
        before = now;
    }
    gone
}

#[test]
fn rides_go_around_a_ring() {
    // By blocks, half of the four lanes stays free.
    for (driving, placed) in [(FOLLOWING, 10), (BLOCKS, 2)] {
        let mut simulation = driven(driving, ring(flat(0.0, 0.0), 60.0, 4, STREET), 10);
        assert_eq!(simulation.rides(), placed);
        assert_eq!(simulation.walkers().len(), placed);
        assert_eq!(simulation.walkers().count(), placed);
        let gone = watch_as(driving, &mut simulation, 120 * SECOND, STREET);
        assert!(gone.iter().all(|&far| far > 1000.0), "{gone:?}");
        for (number, state) in (0..).zip(rides(&simulation)) {
            assert_eq!(state.id, EntityId(FIRST_RIDE + number));
            // On the ring, and looking along it.
            assert!((state.position.x.hypot(state.position.y) - 60.0).abs() < 0.5);
            let along = state.position.y.atan2(state.position.x) + TAU / 4.0;
            assert!((state.heading - along).cos() > 0.99, "{state:?}");
        }
    }
}

#[test]
fn crossing_rings_give_way_to_each_other() {
    assert_eq!(
        two_rings()
            .iter()
            .filter(|lane| !lane.crosses().is_empty())
            .count(),
        4
    );
    // By blocks, one fits on each ring.
    for (driving, least) in [(FOLLOWING, 21), (BLOCKS, 2)] {
        let mut simulation = driven(driving, two_rings(), 24);
        assert!(simulation.rides() >= least, "{}", simulation.rides());
        let gone = watch_as(driving, &mut simulation, 300 * SECOND, STREET);
        assert!(gone.iter().all(|&far| far > 400.0), "{driving:?} {gone:?}");
    }
}

#[test]
fn a_ride_waits_before_a_junction_while_there_is_no_room_after_it() {
    let mut simulation = simulation(two_rings(), 24);
    // On the ring around (-30, 0), 40 m after the junction at (0, 40): a few can queue before it.
    let angle = 40.0_f32.atan2(30.0) + 40.0 / 50.0;
    let person = flat(-30.0 + 50.0 * angle.cos(), 50.0 * angle.sin());
    let mut inside = BTreeMap::new();
    let mut longest_queue = 0;
    for tick in 0..300 * SECOND {
        stands(&mut simulation, person, 1);
        let now = rides(&simulation);
        assert_apart(&now, tick);
        for state in &now {
            let stands = speed(state) < 0.1
                && [40.0, -40.0]
                    .iter()
                    .any(|&y| apart(state.position, flat(0.0, y)) < 6.0);
            let ticks = inside.entry(state.id).or_insert(0);
            *ticks = if stands { *ticks + 1 } else { 0 };
            assert!(
                *ticks < 2 * SECOND,
                "tick {tick}: stands in a junction, {state:?}"
            );
        }
        let queue = now
            .iter()
            .filter(|state| speed(state) < 0.1 && apart(state.position, person) < 40.0)
            .count();
        longest_queue = longest_queue.max(queue);
    }
    // Or the test says nothing.
    assert!(longest_queue >= 4, "{longest_queue}");
}

#[test]
fn whoever_goes_straight_waits_for_the_one_that_has_not_left_the_fork_yet() {
    let mut simulation = simulation(fork(), 8);
    // On the way to the left, so far that a ride stops with its rear barely past the fork.
    let angle = TAU / 4.0 * (6.8 / (TAU * 2.0) - 1.0);
    let person = flat(8.0 * angle.cos(), 8.0 + 8.0 * angle.sin());
    let mut straight = 0;
    for tick in 0..600 * SECOND {
        stands(&mut simulation, person, 1);
        let now = rides(&simulation);
        assert_apart(&now, tick);
        straight += now
            .iter()
            .filter(|state| apart(state.position, flat(30.0, 0.0)) < 0.3)
            .count();
    }
    assert!(straight > 5, "{straight}");
}

/// Like [`Roads`], but the first ride that it gives is slow.
#[derive(Default)]
struct OneSlow(AtomicUsize);

impl Universe for OneSlow {
    fn player(&self) -> KindId {
        Roads.player()
    }

    fn player_stance(&self, wished: StanceId) -> StanceId {
        Roads.player_stance(wished)
    }

    fn ability(&self, _: &EntityState) -> Option<Ability> {
        None
    }

    fn character(&self, seed: u64) -> Box<dyn Character> {
        Roads.character(seed)
    }

    fn ride(&self, seed: u64) -> Option<Ride> {
        let mut ride = grid::ride(seed);
        if self.0.fetch_add(1, Ordering::Relaxed) == 0 {
            ride.top_speed = 3.0;
        }
        Some(ride)
    }

    fn signs(&self, state: &EntityState) -> Signs {
        Roads.signs(state)
    }
}

#[test]
fn a_slow_one_ahead_is_followed() {
    let world = load_world("test", walker()).expect("the test world");
    let mut simulation = Simulation::new(world, walker(), Tick(0))
        .inhabited(Box::new(OneSlow::default()), 0)
        .with_traffic(ring(flat(0.0, 0.0), 60.0, 4, STREET), 6);
    let gone = watch(&mut simulation, 200 * SECOND, STREET);
    // 200 s at 3 m/s: nobody gets farther than the slow one by more than the ring is long, as nobody passes.
    assert!(
        gone.iter().all(|&far| (500.0..977.0).contains(&far)),
        "{gone:?}"
    );
    assert!(gone[0] <= 600.0, "{gone:?}");
}

#[test]
fn rides_come_after_the_characters_and_show_no_signs() {
    for (driving, fit) in [(FOLLOWING, 5), (BLOCKS, 5)] {
        let world = load_world("test", walker()).expect("the test world");
        let town = Urban::new().expect("a town");
        let traffic = (driving.build)(&town, grid::grid(4, &[40.0]), 5, world.start);
        let mut simulation = Simulation::new(world, walker(), Tick(0))
            .inhabited(Box::new(town), 5)
            .driven_by(traffic);
        simulation.step(Tick(0), &[]);
        let placed = simulation.rides();
        assert_eq!(placed, fit);
        assert_eq!(simulation.characters(), 5);
        assert_eq!(simulation.walkers().len(), 5 + placed);
        let states: Vec<EntityState> = simulation.walkers().map(|walker| walker.state).collect();
        assert!(states.is_sorted_by_key(|state| state.id), "{states:?}");
        let town = Urban::new().expect("a town");
        let ridden = rides(&simulation);
        assert_eq!(ridden.len(), placed);
        assert!(
            ridden
                .iter()
                .all(|state| town.signs(state) == Signs::default())
        );
    }
    // What `with_traffic` places is what it always has.
    let town = Urban::new().expect("a town");
    let world = load_world("test", walker()).expect("the test world");
    let simulation = Simulation::new(world, walker(), Tick(0))
        .inhabited(Box::new(town), 5)
        .with_traffic(grid::grid(4, &[40.0]), 5);
    assert_eq!(simulation.rides(), 5);
}

/// A player that stands at `at`. It says so at every tick, or it would leave.
fn stands(simulation: &mut Simulation, at: Vec3, ticks: usize) {
    for _ in 0..ticks {
        let tick = simulation.tick();
        let input = Input {
            entity: EntityId(7),
            connection: 1,
            sequence: u32::try_from(tick.0).expect("few ticks"),
            seen: tick,
            wish: Wish::STAY,
            shots: Shots::NONE,
            board: None,
            motion: None,
        };
        if simulation
            .walkers()
            .all(|walker| walker.state.id != input.entity)
        {
            simulation.enter(&input, at);
        }
        simulation.step(Tick(0), &[input]);
    }
}

/// The distance to the front of a ride from a point on the street ahead of it, if it is near.
fn short_of(state: &EntityState, point: Vec3) -> Option<f32> {
    let gap = point.x - state.position.x - length_of(state.kind) / 2.0;
    (state.position.y.abs() < 1.0 && state.heading.cos() > 0.9 && gap.abs() < 30.0).then_some(gap)
}

#[test]
fn a_ride_stops_for_whoever_stands_in_the_way_and_goes_on_once_it_has_left() {
    for driving in BOTH {
        stops_and_goes_on(driving);
    }
}

fn stops_and_goes_on(driving: Driving) {
    let mut simulation = driven(driving, street(), 1);
    let person = flat(30.0, 0.5);
    // Until the ride has set off, come close and stopped.
    let (mut waited, mut moved) = (0, false);
    loop {
        stands(&mut simulation, person, 1);
        let state = rides(&simulation)[0];
        moved |= speed(&state) > 3.0;
        if moved && speed(&state) < 0.1 && short_of(&state, person).is_some() {
            break;
        }
        waited += 1;
        assert!(waited < 60 * SECOND, "{state:?}");
    }
    stands(&mut simulation, person, 3 * SECOND);
    let state = rides(&simulation)[0];
    let gap = short_of(&state, person).expect("near");
    assert!((1.7..3.0).contains(&gap), "{gap} m short");
    assert!(speed(&state) < 0.2, "{state:?}");
    // The player falls silent, and leaves.
    for _ in 0..30 * SECOND {
        simulation.step(Tick(0), &[]);
    }
    assert_eq!(simulation.walkers().len(), 1);
    let gone = watch_as(driving, &mut simulation, 10 * SECOND, STREET);
    assert!(gone[0] > 50.0, "{gone:?}");
}

#[test]
fn whoever_stays_in_the_way_is_passed_slowly_after_8_s() {
    let mut simulation = simulation(street(), 1);
    let person = flat(30.0, 0.0);
    let (mut stopped, mut passed_at, mut moved) = (0, None, false);
    for _ in 0..90 * SECOND {
        stands(&mut simulation, person, 1);
        let state = rides(&simulation)[0];
        let Some(gap) = short_of(&state, person) else {
            continue;
        };
        if gap < 0.0 {
            passed_at = Some(speed(&state));
            break;
        }
        moved |= speed(&state) > 3.0;
        if moved && speed(&state) < 0.1 {
            stopped += 1;
        }
    }
    assert!(
        (6 * SECOND..10 * SECOND).contains(&stopped),
        "stood for {stopped} ticks"
    );
    let passed_at = passed_at.expect("it went past");
    assert!((0.5..1.1).contains(&passed_at), "{passed_at} m/s");
}

#[test]
fn a_full_ring_takes_no_more_and_nothing_overlaps() {
    // 188 m for rides of 4.3 m and gaps of 2 m, or six blocks.
    for (driving, fits) in [(FOLLOWING, 15..30), (BLOCKS, 3..4)] {
        let mut simulation = driven(driving, ring(flat(0.0, 0.0), 30.0, 6, STREET), 200);
        let placed = simulation.rides();
        assert!(fits.contains(&placed), "{placed}");
        watch_as(driving, &mut simulation, 60 * SECOND, STREET);
        // More than the grid holds: some may stand for good, but nothing overlaps and nothing breaks.
        let mut jam = driven(driving, grid::grid(4, &[40.0]), 500);
        for tick in 0..120 * SECOND {
            jam.step(Tick(0), &[]);
            assert_apart(&rides(&jam), tick);
        }
    }
}

#[test]
fn nobody_can_be_entered_with_the_id_of_a_ride() {
    let lanes = || ring(flat(0.0, 0.0), 60.0, 4, STREET);
    for (driving, fit) in [(FOLLOWING, 3), (BLOCKS, 2)] {
        let world = load_world("test", walker()).expect("the test world");
        // Its own driving, and no universe at all.
        let traffic = (driving.build)(&Roads, lanes(), 3, world.start);
        let alone = Simulation::new(world, walker(), Tick(0)).driven_by(traffic);
        for mut simulation in [driven(driving, lanes(), 3), alone] {
            for id in [FIRST_CHARACTER, FIRST_RIDE, FIRST_RIDE + 1, u64::MAX] {
                let input = Input {
                    entity: EntityId(id),
                    connection: 1,
                    sequence: 1,
                    seen: Tick(0),
                    wish: Wish::STAY,
                    shots: Shots::NONE,
                    board: None,
                    motion: None,
                };
                simulation.enter(&input, Vec3::default());
                simulation.step(Tick(0), &[input]);
            }
            assert_eq!(simulation.walkers().len(), fit);
            assert!(
                simulation
                    .walkers()
                    .all(|walker| walker.controlled.is_none())
            );
        }
    }
}

/// With far more room than rides, nobody ever waits for long.
#[test]
fn at_low_density_on_a_grid_everyone_gets_somewhere() {
    for driving in BOTH {
        for (across, blocks) in [(6, &[40.0][..]), (6, &[60.0, 20.0][..]), (6, &[23.0][..])] {
            let lanes = grid::grid(across, blocks);
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a few dozen"
            )]
            let count = (grid::street_length(&lanes) / 150.0) as usize;
            let mut simulation = driven(driving, lanes, count);
            assert!(
                simulation.rides() * 2 >= count,
                "{driving:?} {}",
                simulation.rides()
            );
            let gone = watch_as(driving, &mut simulation, 600 * SECOND, STREET);
            let least = gone.iter().copied().fold(f32::INFINITY, f32::min);
            assert!(least > 1000.0, "{driving:?} {blocks:?}: {least} m");
        }
    }
}

#[test]
fn without_a_universe_nothing_rides() {
    let world = load_world("test", walker()).expect("the test world");
    let simulation =
        Simulation::new(world, walker(), Tick(0)).with_traffic(grid::grid(4, &[40.0]), 10);
    assert_eq!(simulation.rides(), 0);
}

#[test]
fn the_same_states_on_1_and_4_threads_and_from_run_to_run() {
    for driving in BOTH {
        let run = |threads| {
            let mut simulation = driven(driving, grid::grid(6, &[40.0]), 80)
                .on_threads(NonZeroUsize::new(threads).expect("not zero"))
                .expect("threads");
            let mut all = Vec::new();
            for _ in 0..30 * SECOND {
                stands(&mut simulation, flat(20.0, -20.0), 1);
                all.extend(rides(&simulation));
            }
            all
        };
        let once = run(1);
        assert_eq!(once, run(1));
        assert_eq!(once, run(4));
    }
}

/// Thousands of ticks with one ride per 60 m of street, also where streets of 4 m between junctions hold none of
/// them. The last has streets that hold one each and far more rides: without a change of mind, all end up waiting
/// in circles.
#[test]
fn many_rides_never_overlap_nor_wait_for_long() {
    for (across, blocks, room, ticks) in [
        (8, &[40.0][..], 60.0, 600 * SECOND),
        (8, &[60.0, 20.0][..], 60.0, 300 * SECOND),
        (4, &[120.0][..], 60.0, 300 * SECOND),
        (6, &[23.0][..], 25.0, 300 * SECOND),
    ] {
        let lanes = grid::grid(across, blocks);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a few hundred"
        )]
        let count = (grid::street_length(&lanes) / room) as usize;
        let mut simulation = simulation(lanes, count);
        assert!(
            simulation.rides() * 10 >= count * 8,
            "{}",
            simulation.rides()
        );
        let gone = watch(&mut simulation, ticks, STREET.min(TOP_SPEED));
        let least = gone.iter().copied().fold(f32::INFINITY, f32::min);
        assert!(
            least > 200.0,
            "{across} streets {blocks:?} m apart: {least} m"
        );
    }
}

/// Three streets of 80 m that meet, two of them at a narrow angle: whoever waits must be out of the way of whoever
/// turns.
#[test]
fn nobody_brushes_past_whoever_waits_at_a_narrow_junction() {
    for (driving, degrees) in BOTH
        .into_iter()
        .flat_map(|driving| [30.0_f32, 45.0].map(|degrees| (driving, degrees)))
    {
        let ways: Vec<Way> = (1..)
            .zip([0.0, degrees, 180.0 + degrees / 2.0])
            .map(|(name, angle)| {
                let (sin, cos) = angle.to_radians().sin_cos();
                Way {
                    line: vec![Vec3::default(), Vec3::new(80.0 * cos, 80.0 * sin, 0.0)],
                    ends: [0, name],
                    speed: 8.0,
                    both_ways: true,
                }
            })
            .collect();
        let mut simulation = driven(driving, Lanes::along(&ways).expect("lanes"), 10);
        for tick in 1..=900 * SECOND {
            simulation.step(Tick(0), &[]);
            assert_apart(&rides(&simulation), tick);
        }
    }
}
