//! Rides that leave the ground: how high they get, what they fall on, and how others see them.

use super::*;

/// The top of the ramp, and its end.
const TOP: f32 = 1.8;
const LIP: f32 = 62.0;
const GRAVITY: f32 = 9.81;

fn ramp_with(rides: usize) -> Game {
    Game::within(ramp(TOP, 0.02), Box::new(Roads), rides)
}

/// Takes the ride up the ramp at `speed`, to the last place on it.
fn at_the_lip(game: &mut Game, y: f32, speed: f32) -> EntityState {
    game.take_to(RIDE, Vec3::new(-20.0, y, 0.0), 0.0);
    game.wait(Some(RIDE), 10);
    let mut state = game.state(RIDE);
    let placed = game.placed(DRIVER);
    while state.position.x + state.velocity.x * TICK < LIP {
        let goes = (state.velocity.x + 0.25).min(speed);
        let x = state.position.x + goes * TICK;
        let z = ((x - 50.0) / 12.0).max(0.0) * TOP;
        let up = if x > 50.0 { goes * TOP / 12.0 } else { 0.0 };
        game.say(RIDE, Vec3::new(x, y, z), Vec3::new(goes, 0.0, up), 0.0);
        state = game.state(RIDE);
    }
    assert_eq!(game.placed(DRIVER), placed);
    state
}

/// Where a body thrown from `state` is after `time`.
fn thrown(state: &EntityState, time: f32) -> (Vec3, Vec3) {
    let (at, goes) = (state.position, state.velocity);
    let z = at.z + goes.z * time - GRAVITY / 2.0 * time * time;
    (
        Vec3::new(at.x + goes.x * time, at.y, z),
        Vec3 {
            z: goes.z - GRAVITY * time,
            ..goes
        },
    )
}

#[test]
fn others_see_a_ride_fly_off_a_ramp_as_high_as_it_does_and_as_it_leans() {
    for speed in [12.0_f32, 20.0, 28.0] {
        let mut game = ramp_with(1);
        game.board(DRIVER, RIDE);
        let start = at_the_lip(&mut game, 10.0, speed);
        let placed = game.placed(DRIVER);
        let mut highest = 0.0_f32;
        for tick in 1_u8.. {
            let (at, velocity) = thrown(&start, f32::from(tick) * TICK);
            let lands = at.z < 0.0;
            let at = Vec3 {
                z: at.z.max(0.0),
                ..at
            };
            let lean = Lean {
                pitch: -0.01 * f32::from(tick),
                roll: 0.4,
            };
            let motion = Motion::new(placed.expect("aboard"), at, velocity, 0.0, lean);
            let input = game.input(DRIVER, Some(RIDE), motion);
            game.step(&[input]);
            let seen = game.state(RIDE);
            assert_eq!(game.placed(DRIVER), placed, "{speed} m/s at {at:?}");
            assert!((seen.position.z - at.z).abs() < 0.01, "{at:?} {seen:?}");
            assert_eq!(seen.lean, lean);
            assert_eq!(game.player(DRIVER).position, seen.position);
            highest = highest.max(at.z);
            if lands {
                break;
            }
        }
        assert!(highest > TOP);
    }
}

#[test]
fn a_ride_cannot_stay_in_the_air() {
    let mut game = ramp_with(1);
    game.board(DRIVER, RIDE);
    let start = at_the_lip(&mut game, 10.0, 20.0);
    let placed = game.placed(DRIVER);
    let level = Vec3::new(20.0, 0.0, 0.0);
    let mut ticks = 0_u8;
    while game.placed(DRIVER) == placed {
        ticks += 1;
        assert!(ticks < 40, "it flies on");
        let at = Vec3::new(start.position.x + f32::from(ticks), 10.0, 2.0);
        game.say(RIDE, at, level, 0.0);
    }
    // Then it falls, whatever its driver does.
    game.wait(Some(RIDE), 20);
    let state = game.state(RIDE);
    assert!(state.position.z.abs() < 0.01, "{state:?}");
    assert_eq!(speed(&state), 0.0);
}

#[test]
fn a_ride_does_not_take_off_from_flat_ground_nor_higher_than_its_ramp_throws_it() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    let at = game.state(RIDE).position;
    for up in [1.0, 2.0, 5.0] {
        assert!(game.refuses_leap(Vec3 { z: up, ..at }, 0.0), "{up} m");
    }
    // At 12 m/s, this ramp throws it up with 1.8 m/s: 20 cm, and what its springs add.
    let mut game = ramp_with(1);
    game.board(DRIVER, RIDE);
    let start = at_the_lip(&mut game, 10.0, 12.0).position;
    let high = Vec3::new(start.x + 5.0, 10.0, TOP + 1.5);
    assert!(game.refuses_leap(high, 0.0));
}

#[test]
fn a_ride_in_the_air_is_seen_to_fall_while_its_motions_are_late() {
    let mut game = ramp_with(1);
    game.board(DRIVER, RIDE);
    let start = at_the_lip(&mut game, 10.0, 20.0);
    let (at, velocity) = thrown(&start, 0.2);
    for tick in 1..=4_u8 {
        let (at, velocity) = thrown(&start, f32::from(tick) * TICK);
        game.say(RIDE, at, velocity, 0.0);
    }
    assert!((game.state(RIDE).position.z - at.z).abs() < 0.01);
    assert!((game.state(RIDE).velocity.z - velocity.z).abs() < 0.01);
    for late in 5..=8_u8 {
        game.idle(Some(RIDE));
        let (at, _) = thrown(&start, f32::from(late) * TICK);
        let seen = game.state(RIDE).position;
        assert!((seen.x - at.x).abs() < 0.01, "{seen:?} {at:?}");
        assert!((seen.z - at.z).abs() < 0.12, "{seen:?} {at:?}");
    }
}

#[test]
fn a_ride_whose_driver_is_gone_falls_to_the_ground() {
    let mut game = ramp_with(1);
    game.board(DRIVER, RIDE);
    let start = at_the_lip(&mut game, 10.0, 20.0);
    for tick in 1..=6_u8 {
        let (at, velocity) = thrown(&start, f32::from(tick) * TICK);
        game.say(RIDE, at, velocity, 0.0);
    }
    assert!(game.state(RIDE).position.z > 1.5);
    // Nobody gets out in the air.
    game.idle(None);
    assert_eq!(game.player(DRIVER).aboard, Some(RIDE));
    game.simulation.strike(&[Blow {
        by: EntityId(DRIVER),
        target: EntityId(DRIVER),
        harm: 100,
    }]);
    for _ in 0..30 {
        game.idle(None);
    }
    let (ride, driver) = (game.state(RIDE), game.player(DRIVER));
    assert_eq!(driver.aboard, None);
    assert!(ride.position.z.abs() < 0.01, "{ride:?}");
    assert!(driver.position.z.abs() < 0.01, "{driver:?}");
}

#[test]
fn a_ride_jumps_over_another_one_and_over_a_person() {
    let mut game = ramp_with(2);
    let other = EntityId(FIRST_PARKED + 1);
    game.board(DRIVER, other);
    game.take_to(other, Vec3::new(70.0, 10.0, 0.0), 0.0);
    game.idle(None);
    game.wait(None, 5);
    let input = game.input(OTHER, None, None);
    game.simulation.enter(&input, Vec3::new(78.0, 10.0, 0.0));
    let (stood, person) = (game.state(other).position, game.player(OTHER));
    game.board(DRIVER, RIDE);
    let start = at_the_lip(&mut game, 10.0, 28.0);
    let placed = game.placed(DRIVER);
    for tick in 1..=14_u8 {
        let (at, velocity) = thrown(&start, f32::from(tick) * TICK);
        game.say(RIDE, at, velocity, 0.0);
        assert_eq!(game.placed(DRIVER), placed, "at {at:?}");
    }
    assert!(game.state(RIDE).position.x > 80.0);
    assert_eq!(game.state(other).position, stood);
    assert_eq!(game.player(OTHER).health, person.health);
}

#[test]
fn a_ride_hit_in_the_air_falls_beside_the_other() {
    let mut game = ramp_with(2);
    let other = EntityId(FIRST_PARKED + 1);
    game.board(DRIVER, other);
    game.take_to(other, Vec3::new(66.0, 10.0, 0.0), 0.0);
    game.idle(None);
    game.wait(None, 5);
    game.board(DRIVER, RIDE);
    let start = at_the_lip(&mut game, 10.0, 8.0);
    let placed = game.placed(DRIVER);
    for tick in 1_u8.. {
        let (at, velocity) = thrown(&start, f32::from(tick) * TICK);
        game.say(RIDE, at, velocity, 0.0);
        if game.placed(DRIVER) != placed {
            break;
        }
    }
    assert!(game.state(RIDE).position.z > 0.3);
    game.wait(Some(RIDE), 40);
    let (ride, pushed) = (game.state(RIDE), game.state(other));
    assert!(ride.position.z.abs() < 0.01, "{ride:?}");
    // It came from above, so the two part sideways.
    assert!(
        (ride.position.y - pushed.position.y).abs() >= WIDTH - 0.11,
        "{ride:?} {pushed:?}"
    );
    assert_eq!(speed(&ride), 0.0);
}
