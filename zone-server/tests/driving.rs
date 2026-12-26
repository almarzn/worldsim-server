//! Players at the wheel: they get in and out, the zone takes or refuses their motions, and the traffic brakes for the
//! rides that it does not drive. Everything goes through the inputs and the states of the simulation.

#![allow(
    clippy::expect_used,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;
#[path = "driving/crashes.rs"]
mod crashes;
#[path = "common/grid.rs"]
mod grid;
#[path = "driving/jumps.rs"]
mod jumps;

use common::{Block, geometry, walker, world};
use grid::{Roads, TOP_SPEED, WIDTH, flat, length_of};
use worldsim_core::{
    Ability, Board, Character, Driving, EntityId, EntityState, KindId, Lean, Motion, Ride,
    RideState, Shot, ShotNumber, Shots, Signs, StanceId, Tick, Traffic, Universe, Vec3, Wish,
};
use worldsim_navigation::{Geometry, Lanes, Mesh, Solid, Way};
use worldsim_urban_rules::{STANCES, Urban};
use worldsim_zone_server::{
    Blocks, Blow, FIRST_PARKED, FIRST_RIDE, Following, Input, Judge, Leap, Limits, Simulation,
    Speeds, Walker, World,
};

const SECOND: u64 = 20;
const TICK: f32 = 0.05;
const DRIVER: u64 = 1;
const OTHER: u64 = 2;
/// The wall across the road, far east of where the rides stand.
const WALL_X: f32 = 385.0;
/// The wall along the road, north of it.
const WALL_Y: f32 = 20.0;

fn walls() -> [Block; 2] {
    [
        Block::new((WALL_X, 0.0), (1.0, 30.0), 0.0),
        Block::new((-150.0, WALL_Y + 1.0), (50.0, 1.0), 0.0),
    ]
}

/// One straight road from west to east and back, 800 m long.
fn road() -> Lanes {
    Lanes::along(&[Way {
        line: vec![flat(-400.0, 0.0), flat(400.0, 0.0)],
        ends: [1, 2],
        speed: 14.0,
        both_ways: true,
    }])
    .expect("a road")
}

fn flat_world() -> World {
    world_of(&walls())
}

fn world_of(blocks: &[Block]) -> World {
    let ground = [[-420.0, -30.0, 420.0, 30.0]];
    let mut world = world(&geometry(&ground, blocks), walker());
    world.lanes = road();
    world
}

struct Game {
    simulation: Simulation,
    sequence: u32,
}

impl Game {
    fn new(rides: usize) -> Self {
        Self::of(Box::new(Roads), rides)
    }

    fn of(universe: Box<dyn Universe>, rides: usize) -> Self {
        Self::within(flat_world(), universe, rides)
    }

    fn within(world: World, universe: Box<dyn Universe>, rides: usize) -> Self {
        let simulation = Simulation::new(world, walker(), Tick(0))
            .inhabited(universe, 0)
            .with_rides(rides);
        assert_eq!(simulation.parked(), rides);
        Self {
            simulation,
            sequence: 0,
        }
    }

    fn input(&mut self, entity: u64, board: Option<EntityId>, motion: Option<Motion>) -> Input {
        self.sequence += 1;
        Input {
            entity: EntityId(entity),
            connection: 1,
            sequence: self.sequence,
            seen: self.simulation.tick(),
            wish: Wish::STAY,
            shots: Shots::NONE,
            board: Some(board.map_or(Board::OnFoot, Board::In)),
            motion,
        }
    }

    fn step(&mut self, inputs: &[Input]) {
        self.simulation.step(Tick(0), inputs);
    }

    fn walker(&self, id: EntityId) -> Option<Walker> {
        self.simulation.walkers().find(|one| one.state.id == id)
    }

    fn state(&self, id: EntityId) -> EntityState {
        self.walker(id).expect("in the world").state
    }

    fn player(&self, entity: u64) -> EntityState {
        self.state(EntityId(entity))
    }

    /// Whether the zone refuses a motion to `position`, sent after a while without any.
    fn refuses_leap(&mut self, position: Vec3, heading: f32) -> bool {
        self.wait(Some(RIDE), 9);
        let placed = self.placed(DRIVER);
        self.say(RIDE, position, Vec3::default(), heading);
        self.placed(DRIVER) != placed
    }

    fn placed(&self, entity: u64) -> Option<Tick> {
        let walker = self.walker(EntityId(entity)).expect("in the world");
        walker.controlled.expect("a player").placed
    }

    /// Puts a player beside `ride`, on its left.
    fn beside(&mut self, entity: u64, ride: EntityId, away: f32) {
        let state = self.state(ride);
        let (sin, cos) = state.heading.sin_cos();
        let at = state.position;
        let spot = Vec3::new(at.x - sin * away, at.y + cos * away, 0.0);
        let input = self.input(entity, None, None);
        self.simulation.enter(&input, spot);
    }

    /// A player gets into `ride`.
    fn board(&mut self, entity: u64, ride: EntityId) {
        self.beside(entity, ride, 2.0);
        let input = self.input(entity, Some(ride), None);
        self.step(&[input]);
        assert_eq!(self.player(entity).aboard, Some(ride));
    }

    /// One tick in which the driver says that the ride is at `position`, going at `velocity`.
    fn say(&mut self, ride: EntityId, position: Vec3, velocity: Vec3, heading: f32) {
        let placed = self.placed(DRIVER).expect("at the wheel");
        let motion =
            Motion::new(placed, position, velocity, heading, Lean::default()).expect("finite");
        let input = self.input(DRIVER, Some(ride), Some(motion));
        self.step(&[input]);
    }

    /// One tick in which the driver says nothing new, and wants to be in `board`.
    fn idle(&mut self, board: Option<EntityId>) {
        let input = self.input(DRIVER, board, None);
        self.step(&[input]);
    }

    fn wait(&mut self, board: Option<EntityId>, ticks: u64) {
        for _ in 0..ticks {
            self.idle(board);
        }
    }

    /// Speeds up to `speed` due east, gaining `gains` meters per second each second.
    fn speed_up(&mut self, ride: EntityId, speed: f32, gains: f32) {
        let mut state = self.state(ride);
        let placed = self.placed(DRIVER);
        while state.velocity.x < speed {
            let next = (state.velocity.x + gains * TICK).min(speed);
            let at = state.position;
            let to = Vec3::new(at.x + next * TICK, at.y, at.z);
            self.say(ride, to, Vec3::new(next, 0.0, 0.0), 0.0);
            assert_eq!(self.placed(DRIVER), placed, "at {next} m/s");
            state = self.state(ride);
        }
    }

    /// Takes the ride to `goal` half a meter at a time, and stops there.
    fn take_to(&mut self, ride: EntityId, goal: Vec3, heading: f32) {
        loop {
            let at = self.state(ride).position;
            let (east, north) = (goal.x - at.x, goal.y - at.y);
            let left = east.hypot(north);
            let share = (0.5 / left).min(1.0);
            // A little under the ground, onto which the zone lifts it.
            let to = Vec3::new(at.x + east * share, at.y + north * share, at.z - 0.3);
            self.say(ride, to, Vec3::default(), heading);
            let now = self.state(ride).position;
            assert!(
                (now.x - to.x).hypot(now.y - to.y) < 0.01,
                "refused at {to:?}"
            );
            if left <= 0.5 {
                break;
            }
        }
        // Until the zone believes that it stands.
        for _ in 0..4 {
            self.say(ride, self.state(ride).position, Vec3::default(), heading);
        }
    }
}

const RIDE: EntityId = EntityId(FIRST_PARKED);

fn apart(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn speed(state: &EntityState) -> f32 {
    state.velocity.x.hypot(state.velocity.y)
}

fn ahead(state: &EntityState, meters: f32) -> Vec3 {
    let at = state.position;
    Vec3::new(at.x + meters, at.y, at.z)
}

#[test]
fn parked_rides_stand_still_beside_the_lanes_and_out_of_their_way() {
    let game = Game::new(6);
    let rides: Vec<EntityState> = game.simulation.walkers().map(|one| one.state).collect();
    assert_eq!(rides.len(), 6);
    for (number, ride) in rides.iter().enumerate() {
        assert_eq!(ride.id, EntityId(FIRST_PARKED + number as u64));
        assert_eq!(speed(ride), 0.0);
        assert_eq!(ride.aboard, None);
        for lane in road().iter().filter(|lane| !lane.is_turn()) {
            let beside = (ride.position.y - lane.at(lane.length() / 2.0).y).abs();
            assert!(beside >= WIDTH / 2.0 + WIDTH / 2.0 + 0.99, "{ride:?}");
        }
        for other in &rides[number + 1..] {
            assert!(apart(ride.position, other.position) > 4.0, "{ride:?}");
        }
    }
}

#[test]
fn a_player_gets_in_from_near_and_not_from_far() {
    let mut game = Game::new(1);
    game.beside(DRIVER, RIDE, 3.0 + WIDTH / 2.0 + 0.2);
    game.idle(Some(RIDE));
    assert_eq!(game.player(DRIVER).aboard, None);
    assert_eq!(game.placed(DRIVER), None);

    game.board(OTHER, RIDE);
    assert_eq!(game.placed(OTHER), Some(game.simulation.tick()));
    let (player, ride) = (game.player(OTHER), game.state(RIDE));
    assert_eq!(
        (player.position, player.heading),
        (ride.position, ride.heading)
    );
}

#[test]
fn a_ride_is_taken_by_one_player_only_the_lowest_id_first() {
    let mut game = Game::new(1);
    game.beside(DRIVER, RIDE, 2.0);
    game.beside(OTHER, RIDE, -2.0);
    let inputs = [
        game.input(OTHER, Some(RIDE), None),
        game.input(DRIVER, Some(RIDE), None),
    ];
    game.step(&inputs);
    assert_eq!(game.player(DRIVER).aboard, Some(RIDE));
    assert_eq!(game.player(OTHER).aboard, None);
    // And stays taken.
    let input = game.input(OTHER, Some(RIDE), None);
    game.step(&[input]);
    assert_eq!(game.player(OTHER).aboard, None);
}

#[test]
fn a_motion_moves_the_ride_and_its_driver_who_neither_walks_nor_falls_behind() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    let placed = game.placed(DRIVER);
    game.speed_up(RIDE, 20.0, 6.0);
    let (ride, driver) = (game.state(RIDE), game.player(DRIVER));
    assert!(ride.position.x > 30.0, "{ride:?}");
    assert_eq!(speed(&ride), 20.0);
    assert_eq!(driver.aboard, Some(RIDE));
    assert_eq!(
        (driver.position, driver.velocity, driver.heading),
        (ride.position, ride.velocity, ride.heading)
    );
    assert_eq!(game.placed(DRIVER), placed);
    // A wish to walk moves nobody who is aboard.
    let mut input = game.input(DRIVER, Some(RIDE), None);
    input.wish = Wish::new(0.0, 1.0).expect("a wish");
    game.step(&[input]);
    assert_eq!(game.player(DRIVER).position, game.state(RIDE).position);
}

/// After a refusal: the ride is where it was, stands, and only a motion from the new `placed` counts.
fn refused(game: &mut Game, position: Vec3, velocity: Vec3) {
    let (before, placed) = (game.state(RIDE), game.placed(DRIVER));
    game.say(RIDE, position, velocity, 0.0);
    let after = game.state(RIDE);
    assert_eq!(after.position, before.position, "{position:?} {velocity:?}");
    assert_eq!(speed(&after), 0.0);
    assert_eq!(game.placed(DRIVER), Some(game.simulation.tick()));
    assert_ne!(game.placed(DRIVER), placed);
}

#[test]
fn what_breaks_a_limit_is_refused_and_the_ride_stays() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    game.wait(Some(RIDE), 10);
    let ride = game.state(RIDE);

    // Too far for the time.
    refused(&mut game, ahead(&ride, 20.0), Vec3::default());
    // Too fast.
    let fast = Vec3::new(1.2 * TOP_SPEED, 0.0, 0.0);
    refused(&mut game, ride.position, fast);
    // Gains speed too fast: 6 m/s² is what this ride gives.
    refused(&mut game, ride.position, Vec3::new(20.0, 0.0, 0.0));
    // Into the air.
    let up = Vec3::new(ride.position.x, ride.position.y, 3.5);
    refused(&mut game, up, Vec3::default());
    // Under the ground.
    let down = Vec3::new(ride.position.x, ride.position.y, -1.5);
    refused(&mut game, down, Vec3::default());
}

#[test]
fn a_ride_is_lifted_onto_the_ground_and_keeps_a_little_height() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    game.wait(Some(RIDE), 10);
    let placed = game.placed(DRIVER);
    for (height, is) in [(0.3, 0.3), (-0.8, 0.0)] {
        let at = game.state(RIDE).position;
        game.say(RIDE, Vec3::new(at.x, at.y, height), Vec3::default(), 0.0);
        assert_eq!(game.placed(DRIVER), placed);
        assert!((game.state(RIDE).position.z - is).abs() < 0.01);
        game.wait(Some(RIDE), 10);
    }
}

#[test]
fn a_ride_goes_through_no_wall() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    let y = game.state(RIDE).position.y;
    let near = WALL_X - 1.0 - 3.0;
    let ride = game.state(RIDE);
    // Half a meter at a time, as far as the front allows.
    game.take_to(RIDE, Vec3::new(near, y, ride.position.z), 0.0);
    game.wait(Some(RIDE), 10);
    let at = game.state(RIDE);
    // Into it.
    refused(&mut game, ahead(&at, 2.0), Vec3::default());
    game.wait(Some(RIDE), 10);
    // And past it in one jump, to where nothing is in the way.
    refused(&mut game, ahead(&at, 10.0), Vec3::default());
}

#[test]
fn a_motion_that_starts_from_before_a_correction_is_ignored() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    let old = game.placed(DRIVER).expect("at the wheel");
    game.wait(Some(RIDE), 5);
    let ride = game.state(RIDE);
    refused(&mut game, ahead(&ride, 50.0), Vec3::default());
    let new = game.placed(DRIVER);
    let motion = Motion::new(
        old,
        ahead(&ride, 0.3),
        Vec3::default(),
        0.0,
        Lean::default(),
    )
    .expect("finite");
    let input = game.input(DRIVER, Some(RIDE), Some(motion));
    game.step(&[input]);
    assert_eq!(game.state(RIDE).position, ride.position);
    assert_eq!(game.placed(DRIVER), new);
}

#[test]
fn eight_late_packets_that_come_in_one_tick_are_fine() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    game.speed_up(RIDE, 30.0, 6.0);
    let (ride, placed) = (game.state(RIDE), game.placed(DRIVER));
    // The network holds them back.
    for _ in 0..7 {
        game.step(&[]);
    }
    let late: Vec<Input> = (1..=8_u8)
        .map(|n| {
            let to = ahead(&ride, 30.0 * TICK * f32::from(n));
            let velocity = Vec3::new(30.0, 0.0, 0.0);
            let motion = Motion::new(placed.expect("aboard"), to, velocity, 0.0, Lean::default())
                .expect("finite");
            game.input(DRIVER, Some(RIDE), Some(motion))
        })
        .collect();
    game.step(&late);
    assert_eq!(game.placed(DRIVER), placed);
    assert!(apart(game.state(RIDE).position, ahead(&ride, 12.0)) < 0.01);
}

#[test]
fn nobody_goes_faster_than_allowed_on_average_by_more_than_the_bank() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    let from = game.state(RIDE).position;
    let ticks: u16 = 200;
    // Half as fast again as the limit, saying that it stands, so that only the distance tells.
    for _ in 0..ticks {
        let ride = game.state(RIDE);
        let to = ahead(&ride, 1.5 * 1.1 * TOP_SPEED * TICK);
        game.say(RIDE, to, Vec3::default(), 0.0);
    }
    let gone = apart(from, game.state(RIDE).position);
    let allowed = 1.1 * TOP_SPEED * TICK;
    assert!(gone <= allowed * f32::from(ticks + 10), "{gone}");
    assert!(gone >= allowed * f32::from(ticks) * 0.7, "{gone}");
}

#[test]
fn the_bank_holds_no_more_than_half_a_second() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    game.wait(Some(RIDE), 40);
    let ride = game.state(RIDE);
    refused(
        &mut game,
        ahead(&ride, 1.1 * TOP_SPEED * 0.6),
        Vec3::default(),
    );
}

#[test]
fn others_see_a_ride_go_on_while_a_motion_is_late_then_silence_stops_it_where_it_is() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    game.speed_up(RIDE, 10.0, 6.0);
    let (ride, placed) = (game.state(RIDE), game.placed(DRIVER));
    // Inputs, but no motion.
    for late in [0.5, 1.0, 1.5, 2.0] {
        game.wait(Some(RIDE), 1);
        let seen = game.state(RIDE);
        assert!(apart(seen.position, ahead(&ride, late)) < 0.01, "{seen:?}");
        assert_eq!(speed(&seen), 10.0);
    }
    game.wait(Some(RIDE), 5);
    let seen = game.state(RIDE);
    assert!(apart(seen.position, ahead(&ride, 2.0)) < 0.01, "{seen:?}");
    assert_eq!(speed(&seen), 0.0);
    game.wait(Some(RIDE), 1);
    let stopped = game.state(RIDE);
    assert_eq!((stopped.position, speed(&stopped)), (ride.position, 0.0));
    assert_eq!(speed(&game.player(DRIVER)), 0.0);
    assert_eq!(game.placed(DRIVER), placed);
}

#[test]
fn what_others_see_of_a_late_ride_does_not_count_for_the_next_motion() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    game.speed_up(RIDE, 10.0, 6.0);
    let (ride, placed) = (game.state(RIDE), game.placed(DRIVER));
    game.wait(Some(RIDE), 3);
    // The driver braked at once, which nobody knew.
    game.say(RIDE, ahead(&ride, 0.2), Vec3::default(), 0.0);
    let now = game.state(RIDE);
    assert!(apart(now.position, ahead(&ride, 0.2)) < 0.01, "{now:?}");
    assert_eq!(game.placed(DRIVER), placed);
}

#[test]
fn a_player_gets_out_of_a_slow_ride_only_and_it_then_stands() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    game.speed_up(RIDE, 5.0, 6.0);
    game.idle(None);
    assert_eq!(game.player(DRIVER).aboard, Some(RIDE));
    let ride = game.state(RIDE);
    let placed = game.placed(DRIVER).expect("aboard");
    let slow = Vec3::new(2.5, 0.0, 0.0);
    let motion =
        Motion::new(placed, ahead(&ride, 0.1), slow, 0.0, Lean::default()).expect("finite");
    let input = game.input(DRIVER, None, Some(motion));
    game.step(&[input]);
    let (player, ride) = (game.player(DRIVER), game.state(RIDE));
    assert_eq!((player.aboard, game.placed(DRIVER)), (None, None));
    assert_eq!(speed(&ride), 0.0);
    let away = apart(player.position, ride.position);
    assert!(away > WIDTH / 2.0 + 0.4 && away < 2.0, "{away}");
    // On the left.
    assert!(player.position.y > ride.position.y);
}

#[test]
fn a_player_gets_out_on_the_other_side_of_a_wall() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    // The left side almost against the wall.
    let y = WALL_Y - WIDTH / 2.0 - 0.1;
    game.take_to(RIDE, Vec3::new(-150.0, y, 0.0), 0.0);
    game.idle(None);
    let player = game.player(DRIVER);
    assert_eq!(player.aboard, None);
    assert!(player.position.y < y - WIDTH / 2.0 - 0.4, "{player:?}");
    assert!(walls()[1].distance(player.position) >= 0.39);
}

#[test]
fn a_player_gets_out_where_the_body_fits() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    // Room to stand on the left, but not for a whole body.
    let y = WALL_Y - WIDTH / 2.0 - 0.8;
    game.take_to(RIDE, Vec3::new(-150.0, y, 0.0), 0.0);
    game.idle(None);
    let player = game.player(DRIVER);
    assert_eq!(player.aboard, None);
    assert!(player.position.y < y, "{player:?}");
}

#[test]
fn a_driver_who_goes_out_leaves_the_ride_at_any_speed() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    game.speed_up(RIDE, 15.0, 6.0);
    game.simulation.strike(&[Blow {
        by: EntityId(OTHER),
        target: EntityId(DRIVER),
        harm: 100,
    }]);
    game.idle(Some(RIDE));
    let (player, ride) = (game.player(DRIVER), game.state(RIDE));
    assert_eq!((player.aboard, player.health.percent()), (None, 0));
    assert_eq!(speed(&ride), 0.0);
    assert!(apart(player.position, ride.position) < 2.0);
    game.board(OTHER, RIDE);
}

#[test]
fn a_driver_who_leaves_the_zone_leaves_the_ride_free() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    game.speed_up(RIDE, 15.0, 6.0);
    for _ in 0..10 * SECOND {
        game.step(&[]);
    }
    assert!(game.walker(EntityId(DRIVER)).is_none());
    assert_eq!(speed(&game.state(RIDE)), 0.0);
    game.board(OTHER, RIDE);
}

#[test]
fn an_abandoned_ride_goes_back_to_its_place_once_it_is_free() {
    let mut game = Game::new(2);
    let second = EntityId(FIRST_PARKED + 1);
    let home = game.state(RIDE);
    game.board(DRIVER, RIDE);
    game.take_to(RIDE, ahead(&home, 40.0), 0.0);
    game.idle(None);
    let left = game.state(RIDE);
    assert_eq!(game.player(DRIVER).aboard, None);
    // Another one takes its place, and stays there.
    game.board(OTHER, second);
    let placed = game.placed(OTHER).expect("aboard");
    let mut at = game.state(second).position;
    while apart(at, home.position) > 0.0 {
        let (east, north) = (home.position.x - at.x, home.position.y - at.y);
        let share = (0.5 / east.hypot(north)).min(1.0);
        at = Vec3::new(at.x + east * share, at.y + north * share, at.z);
        let motion =
            Motion::new(placed, at, Vec3::default(), 0.0, Lean::default()).expect("finite");
        let input = game.input(OTHER, Some(second), Some(motion));
        game.step(&[input]);
    }
    assert!(apart(game.state(second).position, home.position) < 0.01);
    let keep = |game: &mut Game, ticks: u64| {
        for _ in 0..ticks {
            let input = game.input(OTHER, Some(second), None);
            game.step(&[input]);
        }
    };
    keep(&mut game, 121 * SECOND);
    assert_eq!(game.state(RIDE).position, left.position);
    // It moves out of the way.
    let mut at = game.state(second).position;
    while at.x < home.position.x + 8.0 {
        at.x += 0.5;
        let motion =
            Motion::new(placed, at, Vec3::default(), 0.0, Lean::default()).expect("finite");
        let input = game.input(OTHER, Some(second), Some(motion));
        game.step(&[input]);
    }
    keep(&mut game, 1);
    assert_eq!(game.state(RIDE).position, home.position);
}

#[test]
fn a_ride_does_not_go_back_before_two_minutes() {
    let mut game = Game::new(1);
    let home = game.state(RIDE);
    game.board(DRIVER, RIDE);
    game.take_to(RIDE, ahead(&home, 10.0), 0.0);
    game.idle(None);
    game.wait(None, 119 * SECOND);
    assert!(apart(game.state(RIDE).position, home.position) > 9.0);
    game.wait(None, 2 * SECOND);
    assert_eq!(game.state(RIDE).position, home.position);
}

#[test]
fn a_second_connection_takes_over_the_wheel() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    game.speed_up(RIDE, 5.0, 6.0);
    let (ride, placed) = (game.state(RIDE), game.placed(DRIVER).expect("aboard"));
    let motion = Motion::new(
        placed,
        ahead(&ride, 0.25),
        ride.velocity,
        0.0,
        Lean::default(),
    )
    .expect("finite");
    let second = Input {
        connection: 2,
        sequence: 1,
        ..game.input(DRIVER, Some(RIDE), Some(motion))
    };
    game.step(&[second]);
    assert!(apart(game.state(RIDE).position, motion.position) < 0.01);
    assert_eq!(game.placed(DRIVER), Some(placed));
    // The first one is no longer heard.
    let back =
        Motion::new(placed, ride.position, Vec3::default(), 0.0, Lean::default()).expect("finite");
    let first = game.input(DRIVER, Some(RIDE), Some(back));
    game.step(&[first]);
    // Others see it go on for the moment.
    let seen = game.state(RIDE).position;
    assert!(apart(seen, ahead(&ride, 0.5)) < 0.01, "{seen:?}");
}

#[test]
fn a_driver_fires_nothing_and_its_shots_are_answered() {
    let mut game = Game::of(Box::new(Urban::new().expect("the town")), 1);
    game.board(DRIVER, RIDE);
    let ride = game.state(RIDE);
    game.beside(OTHER, RIDE, 5.0);
    // So that the shot is aimed at a picture with the target in it.
    game.idle(Some(ride.id));
    let at = game.player(OTHER).position;
    let shot = Shot {
        number: ShotNumber(1),
        seen: game.simulation.tick(),
        at: Vec3::new(at.x, at.y, 1.0),
    };
    let mut input = game.input(DRIVER, Some(ride.id), None);
    let armed = STANCES
        .iter()
        .position(|&s| s == "armed")
        .expect("a stance");
    input.wish = Wish::STAY.with_stance(StanceId(u16::try_from(armed).expect("small")));
    input.shots = Shots::new([shot]).expect("one shot");
    game.step(&[input]);
    let walker = game.walker(EntityId(DRIVER)).expect("there");
    assert_eq!(walker.controlled.expect("a player").shot, ShotNumber(1));
    for _ in 0..SECOND {
        game.idle(Some(ride.id));
        assert_eq!(game.simulation.harms(), []);
    }
    assert_eq!(game.player(OTHER).health.percent(), 100);
}

/// A universe of tanks: one gets in from afar and out at speed, fires from inside, and they kill at a walk.
struct Tanks;

impl Universe for Tanks {
    fn player(&self) -> KindId {
        Roads.player()
    }

    fn player_stance(&self, wished: StanceId) -> StanceId {
        Roads.player_stance(wished)
    }

    fn ability(&self, own: &EntityState) -> Option<Ability> {
        own.aboard.map(|_| Ability {
            range: 30.0,
            harm: 10,
            cooldown: 5,
            stance: StanceId(0),
        })
    }

    fn character(&self, seed: u64) -> Box<dyn Character> {
        Roads.character(seed)
    }

    fn ride(&self, seed: u64) -> Option<Ride> {
        Some(Ride {
            driving: Driving {
                boards_from: 6.0,
                boards_below: 1.0,
                leaves_below: 8.0,
                harms_from: 0.5,
                kills_from: 1.0,
            },
            ..grid::ride(seed)
        })
    }

    fn signs(&self, own: &EntityState) -> Signs {
        Roads.signs(own)
    }
}

#[test]
fn the_universe_says_from_where_one_gets_in_and_at_which_speed_one_gets_out() {
    for (universe, tanks) in [
        (Box::new(Roads) as Box<dyn Universe>, false),
        (Box::new(Tanks), true),
    ] {
        let mut game = Game::of(universe, 1);
        game.beside(DRIVER, RIDE, 5.0);
        game.idle(Some(RIDE));
        assert_eq!(game.player(DRIVER).aboard.is_some(), tanks);
        if !tanks {
            game.board(DRIVER, RIDE);
        }
        game.speed_up(RIDE, 6.0, 2.0);
        game.idle(None);
        assert_eq!(game.player(DRIVER).aboard.is_none(), tanks);
    }
}

#[test]
fn the_universe_says_who_fires_from_a_ride() {
    let mut game = Game::of(Box::new(Tanks), 1);
    game.board(DRIVER, RIDE);
    game.beside(OTHER, RIDE, 5.0);
    game.idle(Some(RIDE));
    let heading = game.player(DRIVER).heading;
    let at = game.player(OTHER).position;
    let mut input = game.input(DRIVER, Some(RIDE), None);
    input.shots = Shots::new([Shot {
        number: ShotNumber(1),
        seen: game.simulation.tick(),
        at: Vec3::new(at.x, at.y, at.z + 1.0),
    }])
    .expect("one shot");
    game.step(&[input]);
    assert_eq!(game.player(OTHER).health.percent(), 90);
    let driver = game.player(DRIVER);
    assert_eq!(driver.aboard, Some(RIDE));
    assert!((driver.heading - heading).abs() < 1e-6, "it turned");
}

type Build = fn(&dyn Universe, Lanes, usize, Vec3) -> Box<dyn Traffic>;

/// Whether a ride of the traffic touches the box of one that lies across the road at `x`.
fn runs_into(other: &EntityState, x: f32, across: &EntityState) -> bool {
    let reach = length_of(other.kind) / 2.0;
    let half_long = length_of(across.kind) / 2.0;
    (other.position.x - x).abs() < reach + WIDTH / 2.0
        && (other.position.y - across.position.y).abs() < half_long + WIDTH / 2.0
}

#[test]
fn rides_of_the_traffic_brake_for_a_ride_across_their_lane_and_never_creep_through_it() {
    let builds: [Build; 2] = [
        |universe, lanes, rides, start| Box::new(Following::new(universe, lanes, rides, start)),
        |universe, lanes, rides, start| Box::new(Blocks::new(universe, lanes, rides, start)),
    ];
    for (kind, build) in builds.into_iter().enumerate() {
        let world = flat_world();
        let traffic = build(&Roads, road(), 6, world.start);
        let mut game = Game {
            simulation: Simulation::new(world, walker(), Tick(0))
                .inhabited(Box::new(Roads), 0)
                .with_rides(1)
                .driven_by(traffic),
            sequence: 0,
        };
        game.board(DRIVER, RIDE);
        // Across the lane beside which it stood.
        let lane_y = road()
            .iter()
            .filter(|lane| !lane.is_turn())
            .map(|lane| lane.at(0.0).y)
            .min_by(|a, b| {
                let ride = game.state(RIDE).position.y;
                (a - ride).abs().total_cmp(&(b - ride).abs())
            })
            .expect("a lane");
        let ride = game.state(RIDE);
        game.take_to(
            RIDE,
            Vec3::new(ride.position.x, lane_y, 0.0),
            std::f32::consts::FRAC_PI_2,
        );
        game.idle(None);
        assert_eq!(game.player(DRIVER).aboard, None);
        let across = game.state(RIDE);
        // Whoever was on it or too close to stop when it got there drives off.
        game.wait(None, 10 * SECOND);
        let mut stopped = 0;
        for tick in 0..100 * SECOND {
            game.step(&[]);
            stopped = 0;
            for other in game.simulation.walkers().map(|one| one.state) {
                if !(FIRST_RIDE..FIRST_PARKED).contains(&other.id.0) {
                    continue;
                }
                assert!(
                    !runs_into(&other, across.position.x, &across),
                    "traffic {kind}, tick {tick}: {other:?} in {across:?}"
                );
                let near = apart(other.position, across.position) < 12.0;
                stopped += u32::from(near && speed(&other) < 0.1);
            }
        }
        assert!(stopped > 0, "traffic {kind}: nobody waits for it");
        assert_eq!(game.state(RIDE).position, across.position);
    }
}

/// The states of a run in which a player takes a ride out into the traffic and walks away from it.
fn run() -> Vec<(u64, [u32; 6])> {
    let mut game = Game {
        simulation: Simulation::new(flat_world(), walker(), Tick(0))
            .inhabited(Box::new(Roads), 0)
            .with_traffic(road(), 8)
            .with_rides(5),
        sequence: 0,
    };
    let mut states = Vec::new();
    game.board(DRIVER, RIDE);
    let ride = game.state(RIDE);
    game.take_to(RIDE, Vec3::new(ride.position.x, 0.0, 0.0), 1.0);
    for tick in 0..30 * SECOND {
        game.idle((tick < 100).then_some(RIDE));
        states.extend(game.simulation.walkers().map(|one| {
            let (p, v) = (one.state.position, one.state.velocity);
            (
                one.state.id.0,
                [p.x, p.y, p.z, v.x, v.y, v.z].map(f32::to_bits),
            )
        }));
    }
    states
}

#[test]
fn the_same_run_gives_the_same_states() {
    assert_eq!(run(), run());
}

#[test]
fn every_judge_holds_a_ride_to_its_speed_and_its_gain_of_speed() {
    let world = flat_world();
    let ride: Ride = grid::ride(0);
    let from = RideState {
        kind: ride.kind,
        position: Vec3::default(),
        velocity: Vec3::new(10.0, 0.0, 0.0),
        heading: 0.0,
        lean: Lean::default(),
    };
    let judges: [&dyn Judge; 2] = [&Speeds, &Limits];
    for judge in judges {
        let answer = |x: f32, velocity: f32, time: f32| {
            let mut motion = Motion {
                placed: Tick(1),
                position: Vec3::new(x, 0.0, 0.0),
                velocity: Vec3::new(velocity, 0.0, 0.0),
                heading: 0.0,
                lean: Lean::default(),
            };
            judge.judge(
                &world,
                &ride,
                &from,
                &mut Leap::new(&from),
                &mut motion,
                time,
            )
        };
        assert_eq!(answer(0.0, 10.0, 0.0), Some(0.0));
        // The distance sets the time: 33 m/s is the most.
        let far = answer(3.3, 10.0, 0.5).expect("within reach");
        assert!((far - 0.1).abs() < 1e-4, "{far}");
        assert_eq!(answer(3.3, 10.0, 0.09), None);
        // So does the speed gained: 7.5 m/s each second is the most.
        let gained = answer(0.0, 13.0, 0.5).expect("gently enough");
        assert!((gained - 0.4).abs() < 1e-4, "{gained}");
        assert_eq!(answer(0.0, 13.0, 0.39), None);
        // Losing speed costs nothing.
        assert_eq!(answer(0.0, 0.0, 0.0), Some(0.0));
        assert_eq!(answer(0.0, -33.5, 100.0), None);
        assert!(answer(0.0, 32.9, 100.0).is_some());
        for wrong in [f32::NAN, f32::INFINITY] {
            assert_eq!(answer(wrong, 10.0, 100.0), None);
            assert_eq!(answer(0.0, wrong, 100.0), None);
        }
    }
}

#[test]
fn a_simulation_judged_by_speeds_lets_a_ride_fly() {
    let mut game = Game {
        simulation: Simulation::new(flat_world(), walker(), Tick(0))
            .inhabited(Box::new(Roads), 0)
            .judged_by(Box::new(Speeds))
            .with_rides(1),
        sequence: 0,
    };
    game.board(DRIVER, RIDE);
    game.wait(Some(RIDE), 10);
    let at = game.state(RIDE).position;
    game.say(RIDE, Vec3::new(at.x, at.y, 8.0), Vec3::default(), 0.0);
    assert_eq!(game.state(RIDE).position.z, 8.0);
}

#[test]
fn a_ride_goes_through_no_gap_that_is_too_narrow_for_it() {
    // Two buildings 10 m deep, 30 cm apart.
    let blocks = [
        Block::new((55.0, -10.0), (5.0, 19.85), 0.0),
        Block::new((55.0, 20.0), (5.0, 9.85), 0.0),
    ];
    let mut game = Game::within(world_of(&blocks), Box::new(Roads), 1);
    game.board(DRIVER, RIDE);
    game.take_to(RIDE, Vec3::new(47.0, 10.0, 0.0), 0.0);
    assert!(game.refuses_leap(Vec3::new(63.0, 10.0, 0.0), 0.0));
}

#[test]
fn a_ride_climbs_no_sheer_wall() {
    let house = [Block::new((60.0, 10.0), (10.0, 10.0), 0.0)];
    let mut game = Game::within(world_of(&house), Box::new(Roads), 1);
    let north = std::f32::consts::FRAC_PI_2;
    game.board(DRIVER, RIDE);
    game.take_to(RIDE, Vec3::new(45.0, 10.0, 0.0), 0.0);
    game.take_to(RIDE, Vec3::new(49.08, 10.0, 0.0), north);
    assert!(game.refuses_leap(Vec3::new(50.05, 10.0, 9.0), north));
    assert!(game.refuses_leap(Vec3::new(54.0, 10.0, 9.0), north));
}

/// Ground that goes up and down from west to east, by the points that `rows` gives.
fn relief(rows: &[(f32, f32)]) -> Mesh {
    let vertices = rows
        .iter()
        .flat_map(|&(x, z)| [Vec3::new(x, -30.0, z), Vec3::new(x, 30.0, z)])
        .collect();
    let last = u32::try_from(rows.len()).expect("a few rows") - 1;
    let triangles = (0..last)
        .map(|row| row * 2)
        .flat_map(|south| [[south, south + 2, south + 3], [south, south + 3, south + 1]])
        .collect();
    Mesh::new(vertices, triangles).expect("a mesh")
}

fn uneven(rows: &[(f32, f32)], obstacles: Vec<Solid>) -> World {
    let ground = Geometry {
        ground: relief(rows),
        obstacles,
    };
    let mut world = world(&ground, walker());
    world.lanes = road();
    world
}

/// The road goes up a ramp of 12 m, `top` high, and from 62 m down again within `drop` meters.
fn ramp(top: f32, drop: f32) -> World {
    uneven(&ramp_rows(top, drop), Vec::new())
}

fn ramp_rows(top: f32, drop: f32) -> [(f32, f32); 5] {
    [
        (-420.0, 0.0),
        (50.0, 0.0),
        (62.0, top),
        (62.0 + drop, 0.0),
        (420.0, 0.0),
    ]
}

#[test]
fn a_ride_drops_off_a_ledge_however_slowly_and_does_not_climb_it() {
    let mut game = Game::within(ramp(1.2, 0.25), Box::new(Roads), 1);
    game.board(DRIVER, RIDE);
    game.take_to(RIDE, Vec3::new(61.9, 10.0, 1.19), 0.0);
    assert!(game.state(RIDE).position.z > 1.1);
    // Onto the face of the drop, where nobody stands.
    let face = Vec3::new(62.1, 10.0, 1.0);
    game.take_to(RIDE, face, 0.0);
    // Its back still stands on the top.
    game.take_to(RIDE, Vec3::new(61.5, 10.0, 1.15), 0.0);
    game.take_to(RIDE, face, 0.0);
    // So it hangs there until all of it is over the edge.
    game.take_to(RIDE, Vec3::new(63.0, 10.0, 0.7), 0.0);
    assert!(game.state(RIDE).position.z > 1.0);
    game.take_to(RIDE, Vec3::new(61.5, 10.0, 1.15), 0.0);
    game.take_to(RIDE, Vec3::new(66.0, 10.0, 0.0), 0.0);
    assert!(game.state(RIDE).position.z.abs() < 0.01);
    // Its front reaches over the top from below.
    game.take_to(RIDE, Vec3::new(62.5, 10.0, 0.0), 0.0);
    assert!(game.state(RIDE).position.z.abs() < 0.01);
    assert!(game.refuses_leap(Vec3::new(61.5, 10.0, 1.15), 0.0));
}

#[test]
fn a_late_motion_that_goes_over_the_top_of_a_ramp_is_fine() {
    let mut game = Game::within(ramp(1.2, 0.25), Box::new(Roads), 1);
    game.board(DRIVER, RIDE);
    game.take_to(RIDE, Vec3::new(56.0, 10.0, 0.6), 0.0);
    assert!(!game.refuses_leap(Vec3::new(66.0, 10.0, 0.4), 0.0));
}

#[test]
fn nobody_gets_in_through_a_wall() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    let beside = Vec3::new(-150.0, WALL_Y - WIDTH / 2.0 - 0.05, 0.0);
    game.take_to(RIDE, beside, 0.0);
    game.idle(None);
    let input = game.input(OTHER, None, None);
    let behind = Vec3::new(-150.0, WALL_Y + 2.45, 0.0);
    game.simulation.enter(&input, behind);
    let input = game.input(OTHER, Some(RIDE), None);
    game.step(&[input]);
    assert_eq!(game.player(OTHER).aboard, None);
}

#[test]
fn a_driver_whose_packets_stop_for_a_while_goes_on_as_fast_as_before() {
    for silent in [8_u8, 11, 16] {
        let mut game = Game::new(1);
        game.board(DRIVER, RIDE);
        game.speed_up(RIDE, 10.0, 5.0);
        let (ride, placed) = (game.state(RIDE), game.placed(DRIVER));
        for _ in 1..silent {
            game.step(&[]);
        }
        let to = ahead(&ride, 10.0 * TICK * f32::from(silent));
        game.say(RIDE, to, Vec3::new(10.0, 0.0, 0.0), 0.0);
        assert_eq!(game.placed(DRIVER), placed, "after {silent} ticks");
    }
}

#[test]
fn two_abandoned_rides_that_stand_in_each_others_places_go_back() {
    let mut game = Game::new(2);
    let two = EntityId(FIRST_PARKED + 1);
    let homes = (game.state(RIDE).position, game.state(two).position);
    let aside = Vec3::new(homes.0.x + 60.0, homes.0.y, 0.0);
    for (ride, goal) in [(RIDE, aside), (two, homes.0), (RIDE, homes.1)] {
        game.board(DRIVER, ride);
        game.take_to(ride, goal, game.state(ride).heading);
        game.idle(None);
    }
    game.wait(None, 119 * SECOND);
    assert_ne!(game.state(RIDE).position, homes.0);
    game.wait(None, 2 * SECOND);
    let now = (game.state(RIDE).position, game.state(two).position);
    assert_eq!(now, homes);
}

#[test]
fn a_ride_gets_down_steep_ground_and_ledges_at_the_pace_of_gravity() {
    const TOP: f32 = 2.9;
    // Sheer, then 70, 60, 50 and 46 degrees.
    for drop in [0.02_f32, 1.06, 1.67, 2.43, 2.8] {
        for speed in [2.0_f32, 5.0, 10.0, 20.0] {
            let mut game = Game::within(ramp(TOP, drop), Box::new(Roads), 1);
            game.board(DRIVER, RIDE);
            let start = 62.0 - speed * speed / 10.0 - 1.0;
            game.take_to(RIDE, Vec3::new(start.max(0.0), 10.0, 0.0), 0.0);
            game.wait(Some(RIDE), 10);
            let placed = game.placed(DRIVER);
            let ground = |x: f32| {
                let up = (x - 50.0) / 12.0;
                TOP * up.min(1.0 - (x - 62.0) / drop).clamp(0.0, 1.0)
            };
            let at = game.state(RIDE).position;
            let (mut x, mut z, mut goes, mut falls) = (at.x, at.z, 0.0_f32, 0.0_f32);
            while x < 72.0 {
                goes = (goes + 5.0 * TICK).min(speed);
                falls += 9.81 * TICK;
                x += goes * TICK;
                z -= falls * TICK;
                if z <= ground(x) {
                    (z, falls) = (ground(x), 0.0);
                }
                let velocity = Vec3::new(goes, 0.0, -falls);
                game.say(RIDE, Vec3::new(x, 10.0, z), velocity, 0.0);
                assert_eq!(game.placed(DRIVER), placed, "{drop} {speed} at {x} {z}");
            }
        }
    }
}

#[test]
fn a_leap_goes_over_no_low_wall() {
    for high in [0.6, 0.85, 0.95] {
        for start in [52.0_f32, 52.1, 52.2, 52.3, 52.4] {
            let mut ground = geometry(&[[-420.0, -30.0, 420.0, 30.0]], &[]);
            let wall = Block::new((55.0, 0.0), (0.1, 30.0), 0.0);
            ground.obstacles = vec![wall.up_to(high)];
            let mut world = world(&ground, walker());
            world.lanes = road();
            let mut game = Game::within(world, Box::new(Roads), 1);
            game.board(DRIVER, RIDE);
            game.take_to(RIDE, Vec3::new(start, 10.0, 0.0), 0.0);
            let refused = game.refuses_leap(Vec3::new(start + 5.0, 10.0, 0.0), 0.0);
            assert!(refused, "{high} m high from {start}");
        }
    }
}

#[test]
fn a_late_ride_is_shown_in_no_wall_and_not_under_the_ground() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    let y = game.state(RIDE).position.y;
    game.take_to(RIDE, Vec3::new(270.0, y, 0.0), 0.0);
    game.wait(Some(RIDE), 10);
    game.speed_up(RIDE, 28.0, 6.0);
    let half = length_of(game.state(RIDE).kind) / 2.0;
    while game.state(RIDE).position.x + 1.4 + half < WALL_X - 1.0 {
        let state = game.state(RIDE);
        // It says that it falls, too.
        let falls = Vec3 {
            z: state.velocity.z - 0.4,
            ..state.velocity
        };
        game.say(RIDE, ahead(&state, 1.4), falls, 0.0);
    }
    for _ in 0..8 {
        game.idle(Some(RIDE));
        let (ride, driver) = (game.state(RIDE), game.player(DRIVER).position);
        assert!(ride.position.x + half <= WALL_X - 1.0 + 0.06, "{ride:?}");
        assert!(ride.position.z.abs() < 0.01, "{ride:?}");
        assert_eq!(driver, ride.position);
    }
}

#[test]
fn a_ride_leaves_a_dock_at_an_angle() {
    const TOP: f32 = 1.0;
    // The dock is solid, and ends at 40 m.
    for degrees in [0.0_f32, 45.0, 60.0] {
        let mut ground = geometry(&[[-420.0, -30.0, 420.0, 30.0]], &[]);
        ground.obstacles = vec![Block::new((-190.0, 0.0), (230.0, 30.0), 0.0).up_to(TOP)];
        let mut world = world(&ground, walker());
        world.start.z = TOP;
        let ends = [-400.0, 0.0].map(|x| Vec3::new(x, 10.0, TOP));
        let way = Way {
            line: ends.to_vec(),
            ends: [1, 2],
            speed: 14.0,
            both_ways: true,
        };
        world.lanes = Lanes::along(&[way]).expect("a road");
        let mut game = Game::within(world, Box::new(Roads), 1);
        let ride = game.state(RIDE).position;
        let input = game.input(DRIVER, None, None);
        let beside = Vec3::new(ride.x, ride.y + 2.0, TOP);
        game.simulation.enter(&input, beside);
        game.idle(Some(RIDE));
        let heading = degrees.to_radians();
        game.take_to(RIDE, Vec3::new(35.0, -25.0, TOP), 0.0);
        game.take_to(RIDE, Vec3::new(35.0, -25.0, TOP), heading);
        let placed = game.placed(DRIVER);
        let mut at = game.state(RIDE).position;
        let (mut goes, mut falls) = (0.0_f32, 0.0_f32);
        while at.x < 48.0 {
            goes = (goes + 5.0 * TICK).min(10.0);
            falls += 9.81 * TICK;
            at.x += goes * heading.cos() * TICK;
            at.y += goes * heading.sin() * TICK;
            let floor = if at.x < 40.0 { TOP } else { 0.0 };
            at.z -= falls * TICK;
            if at.z <= floor {
                (at.z, falls) = (floor, 0.0);
            }
            let velocity = Vec3::new(goes * heading.cos(), goes * heading.sin(), -falls);
            game.say(RIDE, at, velocity, heading);
            assert_eq!(game.placed(DRIVER), placed, "{degrees} at {at:?}");
        }
        assert!(game.state(RIDE).position.z.abs() < 0.01);
    }
}

#[test]
fn a_fall_that_it_makes_up_gives_a_ride_no_speed() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    game.wait(Some(RIDE), 9);
    let (at, placed) = (game.state(RIDE).position, game.placed(DRIVER));
    game.say(RIDE, at, Vec3::new(0.0, 0.0, -30.0), 0.0);
    assert_ne!(game.placed(DRIVER), placed);
    let placed = game.placed(DRIVER);
    game.say(RIDE, at, Vec3::new(0.0, 0.0, -0.4), 0.0);
    assert_eq!(game.placed(DRIVER), placed);
    game.say(RIDE, at, Vec3::new(20.0, 0.0, 0.0), 0.0);
    assert_ne!(game.placed(DRIVER), placed);
}

#[test]
fn a_late_ride_is_not_shown_on_top_of_a_low_wall() {
    let mut ground = geometry(&[[-420.0, -30.0, 420.0, 30.0]], &[]);
    ground.obstacles = vec![Block::new((0.0, 20.5), (400.0, 0.5), 0.0).up_to(0.9)];
    let mut world = world(&ground, walker());
    world.lanes = road();
    let mut game = Game::within(world, Box::new(Roads), 1);
    game.board(DRIVER, RIDE);
    let x = game.state(RIDE).position.x;
    game.take_to(RIDE, Vec3::new(x, -28.0, 0.0), 0.0);
    // It slides sideways.
    let mut goes = 0.0_f32;
    while game.state(RIDE).position.y + goes * TICK < 20.0 - WIDTH / 2.0 {
        let at = game.state(RIDE).position;
        goes = (goes + 0.25).min(28.0);
        let to = Vec3::new(x, at.y + goes * TICK, 0.0);
        game.say(RIDE, to, Vec3::new(0.0, goes, 0.0), 0.0);
    }
    for _ in 0..4 {
        game.idle(Some(RIDE));
        let shown = game.state(RIDE).position;
        assert!(
            shown.y < 20.0 - WIDTH / 2.0 + 0.1 && shown.z.abs() < 0.01,
            "{shown:?}"
        );
    }
}

fn shoots(game: &mut Game, number: u32, board: Option<EntityId>, at: Vec3) -> Input {
    let mut input = game.input(DRIVER, board, None);
    let armed = STANCES
        .iter()
        .position(|&s| s == "armed")
        .expect("a stance");
    input.wish = Wish::STAY.with_stance(StanceId(u16::try_from(armed).expect("small")));
    input.shots = Shots::new([Shot {
        number: ShotNumber(number),
        seen: game.simulation.tick(),
        at,
    }])
    .expect("one");
    input
}

#[test]
fn a_shot_aimed_at_the_wheel_is_not_fired_after_getting_out() {
    let mut game = Game::of(Box::new(Urban::new().expect("the town")), 1);
    game.beside(DRIVER, RIDE, 2.0);
    game.beside(OTHER, RIDE, 6.0);
    game.idle(None);
    let at = game.player(OTHER).position;
    let at = Vec3::new(at.x, at.y, 1.0);
    let input = shoots(&mut game, 1, Some(RIDE), at);
    game.step(&[input]);
    let input = shoots(&mut game, 2, Some(RIDE), at);
    game.step(&[input]);
    let before = game.player(OTHER).health.percent();
    for _ in 0..10 {
        let mut input = shoots(&mut game, 2, None, at);
        input.shots = Shots::NONE;
        game.step(&[input]);
    }
    assert_eq!(
        game.player(OTHER).health.percent(),
        before,
        "a shot aimed at the wheel was fired"
    );
}

#[test]
fn a_shot_aimed_on_foot_is_not_fired_from_a_ride() {
    let mut game = Game::of(Box::new(Tanks), 1);
    game.beside(DRIVER, RIDE, 5.0);
    game.beside(OTHER, RIDE, -5.0);
    game.idle(None);
    let at = game.player(OTHER).position;
    let mut late = shoots(&mut game, 1, Some(RIDE), Vec3::new(at.x, at.y, 1.0));
    game.idle(Some(RIDE));
    game.sequence += 1;
    late.sequence = game.sequence;
    game.step(&[late]);
    assert_eq!(
        game.player(OTHER).health.percent(),
        100,
        "aimed on foot, fired from the ride"
    );
}

#[test]
fn a_ride_that_stands_harms_nobody_whatever_its_driver_claims() {
    let mut game = Game::of(Box::new(Tanks), 1);
    game.board(DRIVER, RIDE);
    game.wait(Some(RIDE), 10);
    game.beside(OTHER, RIDE, 0.9);
    let start = game.state(RIDE).position;
    game.say(RIDE, start, Vec3::new(1.0, 0.0, 0.0), 0.0);
    assert_eq!(game.player(OTHER).health.percent(), 100);
}

/// Tanks low and narrow enough to go under a roof that is lower than a walker's eyes.
struct Low;
impl Universe for Low {
    fn player(&self) -> KindId {
        Roads.player()
    }
    fn player_stance(&self, wished: StanceId) -> StanceId {
        Roads.player_stance(wished)
    }
    fn ability(&self, own: &EntityState) -> Option<Ability> {
        Tanks.ability(own)
    }
    fn character(&self, seed: u64) -> Box<dyn Character> {
        Roads.character(seed)
    }
    fn ride(&self, seed: u64) -> Option<Ride> {
        Tanks.ride(seed).map(|ride| Ride {
            width: 1.2,
            height: 1.2,
            ..ride
        })
    }
    fn signs(&self, own: &EntityState) -> Signs {
        Roads.signs(own)
    }
}

#[test]
fn a_driver_does_not_fire_through_the_roof_above_its_ride() {
    let mut geometry = geometry(&[[-420.0, -30.0, 420.0, 30.0]], &[]);
    let block = Block::new((0.0, -15.0), (10.0, 5.0), 0.0);
    let vertices = [1.4, 1.5]
        .into_iter()
        .flat_map(|z| block.0.map(|(x, y)| Vec3::new(x, y, z)))
        .collect();
    let triangles = [
        [0, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ]
    .iter()
    .flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]])
    .collect();
    let roof = Solid::new(Mesh::new(vertices, triangles).expect("a mesh")).expect("closed");
    geometry.obstacles.push(roof);
    let mut world = world(&geometry, walker());
    world.lanes = road();
    let mut game = Game::within(world, Box::new(Low), 1);
    game.board(DRIVER, RIDE);
    game.take_to(RIDE, Vec3::new(0.0, -15.0, 0.0), 0.0);
    let input = game.input(OTHER, None, None);
    game.simulation.enter(&input, Vec3::new(5.0, -15.0, 1.5));
    game.wait(Some(RIDE), 2);
    let at = game.player(OTHER).position;
    let input = shoots(&mut game, 1, Some(RIDE), Vec3::new(at.x, at.y, at.z + 0.5));
    game.step(&[input]);
    assert_eq!(game.player(OTHER).health.percent(), 100, "through the roof");
}
