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

/// Ground that goes up and down from west to east, by the points that `rows` gives, with blocks `tall` meters high.
fn uneven(rows: &[(f32, f32)], blocks: &[Block], tall: f32) -> World {
    let vertices = rows
        .iter()
        .flat_map(|&(x, z)| [Vec3::new(x, -30.0, z), Vec3::new(x, 30.0, z)])
        .collect();
    let last = u32::try_from(rows.len()).expect("a few rows") - 1;
    let triangles = (0..last)
        .map(|row| row * 2)
        .flat_map(|south| [[south, south + 2, south + 3], [south, south + 3, south + 1]])
        .collect();
    let ground = Geometry {
        ground: Mesh::new(vertices, triangles).expect("a mesh"),
        obstacles: blocks.iter().map(|block| block.up_to(tall)).collect(),
    };
    let mut world = world(&ground, walker());
    world.lanes = road();
    world
}

/// The height of the ground at `x`, and its slope.
fn under(rows: &[(f32, f32)], x: f32) -> (f32, f32) {
    let ends = rows
        .windows(2)
        .find(|ends| x <= ends[1].0)
        .expect("on the ground");
    let slope = (ends[1].1 - ends[0].1) / (ends[1].0 - ends[0].0);
    (ends[0].1 + slope * (x - ends[0].0), slope)
}

/// A point that gains speed up to `top`, follows the ground, and flies as soon as it drops away. Gives where the zone
/// refuses it, if it does before `until`.
fn honest(rows: &[(f32, f32)], top: f32, until: f32) -> Option<Vec3> {
    let mut game = Game::within(uneven(rows, &[], 1.0), Box::new(Roads), 1);
    fly(&mut game, rows, top, until)
}

fn fly(game: &mut Game, rows: &[(f32, f32)], top: f32, until: f32) -> Option<Vec3> {
    const PARTS: u8 = 50;
    let part = TICK / f32::from(PARTS);
    game.board(DRIVER, RIDE);
    let start = (until - 200.0).max(-100.0);
    game.take_to(RIDE, Vec3::new(start, 10.0, 0.0), 0.0);
    game.wait(Some(RIDE), 10);
    let placed = game.placed(DRIVER);
    let mut at = game.state(RIDE).position;
    let mut goes = Vec3::default();
    while at.x < until {
        for _ in 0..PARTS {
            let (ground, slope) = under(rows, at.x);
            if at.z <= ground + 1e-3 {
                goes.x = (goes.x + 5.0 * part).min(top);
                goes.z = goes.z.max(slope * goes.x);
            }
            at.x += goes.x * part;
            goes.z -= GRAVITY * part;
            at.z += goes.z * part;
            let (ground, slope) = under(rows, at.x);
            if at.z <= ground {
                (at.z, goes.z) = (ground, slope * goes.x);
            }
        }
        game.say(RIDE, at, goes, 0.0);
        if game.placed(DRIVER) != placed {
            return Some(at);
        }
    }
    None
}

#[test]
fn a_ride_flies_off_any_ramp_onto_a_plateau_or_past_its_end() {
    for (long, slope) in [
        (12.0_f32, 0.15_f32),
        (12.0, 0.25),
        (12.0, 0.4),
        (2.0, 0.25),
        (2.0, 0.36),
        (3.0, 0.36),
    ] {
        let (lip, top) = (50.0 + long, long * slope);
        for beyond in [top, 0.0] {
            let rows = [
                (-420.0, 0.0),
                (50.0, 0.0),
                (lip, top),
                (lip + 0.02, beyond),
                (420.0, beyond),
            ];
            for speed in [14.0, 20.0, 28.0] {
                let refused = honest(&rows, speed, 120.0);
                assert_eq!(refused, None, "{long} m, {slope}, {beyond}, {speed} m/s");
            }
        }
    }
}

#[test]
fn a_ride_at_its_top_speed_falls_off_a_high_ledge() {
    let rows = [
        (-420.0, 0.0),
        (100.0, 0.0),
        (250.0, 12.0),
        (300.0, 12.0),
        (300.02, 0.0),
        (420.0, 0.0),
    ];
    assert_eq!(honest(&rows, TOP_SPEED, 360.0), None);
}

#[test]
fn refusals_do_not_lift_a_ride() {
    for answers_after in [0, 1, 3] {
        let mut game = Game::new(1);
        game.board(DRIVER, RIDE);
        game.wait(Some(RIDE), 10);
        for _ in 0..60 {
            let at = game.state(RIDE).position;
            let higher = Vec3 {
                z: at.z + 0.45,
                ..at
            };
            game.say(RIDE, higher, Vec3::default(), 0.0);
            assert!(game.state(RIDE).position.z < 1.0);
            // Out of the world, to be refused.
            game.say(RIDE, Vec3 { x: 9000.0, ..at }, Vec3::default(), 0.0);
            game.wait(Some(RIDE), answers_after);
        }
    }
}

#[test]
fn a_ride_that_only_claims_to_be_fast_does_not_leap() {
    let mut game = ramp_with(1);
    game.board(DRIVER, RIDE);
    game.take_to(RIDE, Vec3::new(60.0, 10.0, 0.0), 0.0);
    let at = game.state(RIDE).position;
    let mut claims = 0.0_f32;
    for _ in 0..120 {
        claims = (claims + 0.25).min(TOP_SPEED);
        game.say(RIDE, at, Vec3::new(claims, 0.0, 0.0), 0.0);
    }
    let placed = game.placed(DRIVER);
    let (on, leaps) = (0.3, 2.3);
    let claims = Vec3::new(claims, 0.0, 0.0);
    let next = Vec3 {
        x: at.x + on,
        z: at.z + on * TOP / 12.0,
        ..at
    };
    game.say(RIDE, next, claims, 0.0);
    assert_eq!(game.placed(DRIVER), placed);
    let leap = Vec3 {
        z: next.z + leaps,
        ..next
    };
    game.say(RIDE, leap, claims, 0.0);
    assert_ne!(game.placed(DRIVER), placed);
}

#[test]
fn a_ride_that_falls_onto_an_edge_can_drive_away() {
    let rows = |top: f32| {
        [
            (-420.0, 0.0),
            (50.0, 0.0),
            (LIP, top),
            (LIP + 0.02, 0.0),
            (420.0, 0.0),
        ]
    };
    // A thin wall across, then a block under one side.
    let across = Block::new((70.0, 10.0), (0.1, 3.0), 0.0);
    let beside = Block::new((80.0, 13.4), (8.0, 3.0), 0.0);
    for (block, tall, top, speed, silent) in [
        (across, 1.0, TOP, 20.0, 68.2),
        (beside, 1.0, 4.2, 28.0, 82.0),
        (beside, 1.6, 4.2, 28.0, 82.0),
        (beside, 2.2, 4.2, 28.0, 82.0),
    ] {
        let rows = rows(top);
        let mut game = Game::within(uneven(&rows, &[block], tall), Box::new(Roads), 1);
        assert_eq!(fly(&mut game, &rows, speed, silent), None);
        assert!(game.state(RIDE).position.z > tall);
        game.wait(Some(RIDE), 3 * SECOND);
        let rests = game.state(RIDE).position;
        assert!(rests.z < tall + 0.01, "{rests:?}");
        // Backward or forward, whichever way is free.
        let leaves = [-0.3, 0.3].into_iter().any(|on| {
            (0..10).all(|_| {
                let (at, placed) = (game.state(RIDE).position, game.placed(DRIVER));
                let to = Vec3 { x: at.x + on, ..at };
                game.say(RIDE, to, Vec3::default(), 0.0);
                game.placed(DRIVER) == placed
            })
        });
        assert!(leaves, "{tall} m: stuck at {rests:?}");
    }
}

#[test]
fn a_correction_on_the_ground_puts_a_ride_on_its_wheels() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    game.wait(Some(RIDE), 10);
    let at = game.state(RIDE).position;
    let lean = Lean {
        pitch: -0.9,
        roll: 3.1,
    };
    let placed = game.placed(DRIVER).expect("aboard");
    for (x, leans) in [(at.x, lean), (9000.0, Lean::default())] {
        let to = Vec3 { x, ..at };
        let motion = Motion::new(placed, to, Vec3::default(), 0.0, lean);
        let input = game.input(DRIVER, Some(RIDE), motion);
        game.step(&[input]);
        assert_eq!(game.state(RIDE).lean, leans);
    }
}
