//! Rides that run into each other and into people.

use worldsim_core::Health;
use worldsim_zone_server::Ghosts;

use super::*;

const SECOND_RIDE: EntityId = EntityId(FIRST_PARKED + 1);
const NPC: EntityId = EntityId(FIRST_RIDE);

/// The driver stands on the road west of `target`, `away` meters from it, and has reached `speed` just before it.
fn run_up(game: &mut Game, target: Vec3, speed: f32) {
    let gains = 6.0;
    let far = speed * speed / (2.0 * gains) + 8.0;
    game.take_to(RIDE, Vec3::new(target.x - far, target.y, 0.0), 0.0);
    game.wait(Some(RIDE), 10);
    game.speed_up(RIDE, speed, gains);
}

/// Goes on due east at the speed it has, until the zone decides something. `false` if it does not in 2 s.
fn drive_into(game: &mut Game) -> bool {
    let placed = game.placed(DRIVER);
    for _ in 0..2 * SECOND {
        let state = game.state(RIDE);
        let to = ahead(&state, state.velocity.x * TICK);
        game.say(RIDE, to, state.velocity, 0.0);
        if game.placed(DRIVER) != placed {
            return true;
        }
    }
    false
}

/// The two boxes, both along the road, are apart or barely touch.
fn clear_of(a: &EntityState, b: &EntityState) -> bool {
    let long = f32::midpoint(length_of(a.kind), length_of(b.kind));
    (a.position.x - b.position.x).abs() > long - 0.15
        || (a.position.y - b.position.y).abs() > WIDTH - 0.15
}

#[test]
fn a_ride_run_into_slides_away_and_the_driver_starts_again_from_the_crash() {
    let mut game = Game::new(2);
    let target = game.state(SECOND_RIDE);
    game.board(DRIVER, RIDE);
    run_up(&mut game, target.position, 10.0);
    let before = game.placed(DRIVER).expect("at the wheel");
    assert!(drive_into(&mut game));

    let (own, hit) = (game.state(RIDE), game.state(SECOND_RIDE));
    assert_eq!(game.placed(DRIVER), Some(game.simulation.tick()));
    assert!((2.0..6.0).contains(&own.velocity.x), "{own:?}");
    assert!((4.0..8.0).contains(&hit.velocity.x), "{hit:?}");
    assert!(clear_of(&own, &hit), "{own:?} {hit:?}");
    assert_eq!(game.player(DRIVER).position, own.position);

    // What the driver sent before it knew does not undo the crash.
    let late = Motion::new(
        before,
        ahead(&own, 0.5),
        Vec3::default(),
        0.0,
        Lean::default(),
    )
    .expect("finite");
    let input = game.input(DRIVER, Some(RIDE), Some(late));
    game.step(&[input]);
    assert!(game.state(RIDE).velocity.x > 2.0);
    game.wait(Some(RIDE), 3 * SECOND);
    let (own, end) = (game.state(RIDE), game.state(SECOND_RIDE));
    assert_eq!((speed(&own), speed(&end)), (0.0, 0.0));
    assert!((1.0..7.0).contains(&(end.position.x - hit.position.x)));
    assert!(clear_of(&own, &end));
    // And it drives on.
    let placed = game.placed(DRIVER);
    game.say(RIDE, ahead(&own, -0.2), Vec3::default(), 0.0);
    assert_eq!(game.placed(DRIVER), placed);
}

#[test]
fn a_crash_can_throw_a_ride_up() {
    let mut game = Game::new(2);
    let target = game.state(SECOND_RIDE);
    game.board(DRIVER, RIDE);
    run_up(&mut game, target.position, 10.0);
    assert!(drive_into(&mut game));
    let (at, placed) = (game.state(RIDE).position, game.placed(DRIVER));
    game.wait(Some(RIDE), 4);
    game.say(RIDE, Vec3 { z: 1.5, ..at }, Vec3::default(), 0.0);
    assert_eq!(game.placed(DRIVER), placed);
    assert!((game.state(RIDE).position.z - 1.5).abs() < 0.01);
}

#[test]
fn ghosts_drive_through_each_other() {
    let mut game = Game::new(2);
    game.simulation = game.simulation.crashing_by(Box::new(Ghosts));
    let target = game.state(SECOND_RIDE);
    game.board(DRIVER, RIDE);
    run_up(&mut game, target.position, 10.0);
    assert!(!drive_into(&mut game));
    assert!(game.state(RIDE).position.x > target.position.x + 4.0);
    assert_eq!(game.state(SECOND_RIDE), target);
}

#[test]
fn two_drivers_head_on_are_both_thrown_back_in_the_same_tick() {
    let mut game = Game::new(2);
    let target = game.state(SECOND_RIDE);
    game.board(DRIVER, RIDE);
    game.board(OTHER, SECOND_RIDE);
    run_up(&mut game, target.position, 12.0);
    assert!(drive_into(&mut game));
    assert_eq!(game.placed(DRIVER), Some(game.simulation.tick()));
    assert_eq!(game.placed(OTHER), Some(game.simulation.tick()));
    assert!(speed(&game.player(OTHER)) > 4.0);
}

#[test]
fn a_ride_of_the_traffic_is_pushed_off_its_lane_then_goes_back_and_drives_on() {
    let versions: [Build; 2] = [
        |universe, lanes, rides, start| Box::new(Following::new(universe, lanes, rides, start)),
        |universe, lanes, rides, start| Box::new(Blocks::new(universe, lanes, rides, start)),
    ];
    for traffic in versions {
        let mut game = Game::new(1);
        let traffic = traffic(&Roads, road(), 1, flat_world().start);
        game.simulation = game.simulation.driven_by(traffic);
        game.board(DRIVER, RIDE);
        // Stands on its lane until it waits there, then runs into its front.
        let lane = game.state(NPC).position.y;
        let from = if game.state(NPC).heading.abs() < 1.0 {
            1.0
        } else {
            -1.0
        };
        let goal = Vec3::new(0.0, lane, 0.0);
        game.take_to(RIDE, goal, 0.0);
        // It may have to come round by the other lane first.
        game.wait(Some(RIDE), 160 * SECOND);
        let waits = game.state(NPC);
        assert_eq!(speed(&waits), 0.0);
        let gap = (waits.position.x - goal.x).abs();
        assert!((4.0..8.0).contains(&gap), "{waits:?}");

        let placed = game.placed(DRIVER);
        let mut push: f32 = 0.0;
        while game.placed(DRIVER) == placed {
            push = (push + 6.0 * TICK).min(8.0);
            let own = game.state(RIDE);
            assert!((own.position.x - goal.x).abs() < 8.0, "it went through");
            let velocity = Vec3::new(-from * push, 0.0, 0.0);
            game.say(RIDE, ahead(&own, velocity.x * TICK), velocity, 0.0);
        }
        game.wait(Some(RIDE), 2 * SECOND);
        let off = game.state(NPC);
        assert!(
            (waits.position.x - off.position.x) * from > 0.4,
            "{waits:?} {off:?}"
        );
        assert_eq!(speed(&off), 0.0);
        // The driver leaves the way free.
        let own = game.state(RIDE);
        game.take_to(RIDE, Vec3::new(own.position.x, -12.0, 0.0), 0.0);
        game.wait(Some(RIDE), 15 * SECOND);
        let on = game.state(NPC);
        assert_eq!(on.position.y, lane);
        assert!((on.position.x - waits.position.x) * from > 10.0, "{on:?}");
    }
}

#[test]
fn a_driver_harms_whoever_it_runs_into_once_and_not_at_a_walk() {
    // Its universe says how fast a tank harms and kills.
    for (goes, tank, least, most) in [
        (9.0, false, 40, 60),
        (20.0, false, 0, 0),
        (2.0, false, 100, 100),
        (2.0, true, 0, 0),
    ] {
        let mut game = if tank {
            Game::of(Box::new(Tanks), 1)
        } else {
            Game::new(1)
        };
        game.board(DRIVER, RIDE);
        let spot = Vec3::new(0.0, -8.0, 0.0);
        run_up(&mut game, spot, goes);
        let input = game.input(OTHER, None, None);
        game.simulation.enter(&input, spot);
        let mut harms = 0;
        let mut least_health = Health::FULL;
        for _ in 0..8 * SECOND {
            let state = game.state(RIDE);
            if state.position.x > 12.0 {
                break;
            }
            game.say(RIDE, ahead(&state, goes * TICK), state.velocity, 0.0);
            harms += game.simulation.harms().len();
            least_health = least_health.min(game.player(OTHER).health);
        }
        assert!(game.state(RIDE).position.x > 5.0);
        assert!(
            (least..=most).contains(&least_health.percent()),
            "{goes}: {least_health:?}"
        );
        assert_eq!(harms, usize::from(tank || goes > 3.0), "{goes}");
        assert!(
            game.simulation
                .harms()
                .iter()
                .all(|harm| harm.by == EntityId(DRIVER))
        );
    }
}

#[test]
fn a_ride_pushed_against_a_wall_stops_there() {
    let mut game = Game::new(2);
    // Takes the second one close to the wall across the road, and leaves it there.
    game.board(DRIVER, SECOND_RIDE);
    let near = Vec3::new(WALL_X - 6.0, -8.0, 0.0);
    game.take_to(SECOND_RIDE, near, 0.0);
    game.idle(None);
    assert_eq!(game.player(DRIVER).aboard, None);
    game.board(DRIVER, RIDE);
    run_up(&mut game, near, 25.0);
    assert!(drive_into(&mut game));
    game.wait(Some(RIDE), 5 * SECOND);
    let pushed = game.state(SECOND_RIDE);
    let front = pushed.position.x + length_of(pushed.kind) / 2.0;
    assert_eq!(speed(&pushed), 0.0);
    assert!((WALL_X - 3.0..WALL_X - 0.9).contains(&front), "{pushed:?}");
}

/// The driver on a road with traffic, in the way of a queue that has come to wait for it.
fn queue(rides: usize) -> Game {
    let mut game = Game::new(1);
    let traffic = Following::new(&Roads, road(), rides, flat_world().start);
    game.simulation = game.simulation.driven_by(Box::new(traffic));
    game.board(DRIVER, RIDE);
    game.take_to(RIDE, Vec3::new(0.0, LANE, 0.0), 0.0);
    game.wait(Some(RIDE), 160 * SECOND);
    game
}

/// The lane to the east.
const LANE: f32 = -1.75;

/// Backs off, then runs into the front of the queue at up to `speed`.
fn ram(game: &mut Game, back: f32, speed: f32) {
    let at = game.state(RIDE).position;
    game.take_to(RIDE, Vec3::new(at.x + back, at.y, 0.0), 0.0);
    let placed = game.placed(DRIVER);
    let mut goes: f32 = 0.0;
    while game.placed(DRIVER) == placed {
        goes = (goes + 6.0 * TICK).min(speed);
        let own = game.state(RIDE);
        let velocity = Vec3::new(-goes, 0.0, 0.0);
        game.say(RIDE, ahead(&own, -goes * TICK), velocity, 0.0);
    }
}

#[test]
fn two_rides_that_only_touch_are_left_to_their_driver() {
    for (speed, overlap, decided) in [(1.0, 0.25, false), (1.0, 0.45, true), (2.5, 0.25, true)] {
        let mut game = Game::new(2);
        let target = game.state(SECOND_RIDE);
        game.board(DRIVER, RIDE);
        let long = f32::midpoint(length_of(target.kind), length_of(game.state(RIDE).kind));
        let touches = Vec3::new(target.position.x - long, target.position.y, 0.0);
        for back in [12.0, 0.2] {
            let spot = Vec3::new(touches.x - back, touches.y, 0.0);
            game.take_to(RIDE, spot, 0.0);
        }
        let placed = game.placed(DRIVER);
        let into = Vec3::new(touches.x + overlap, touches.y, 0.0);
        game.say(RIDE, into, Vec3::new(speed, 0.0, 0.0), 0.0);
        assert_eq!(game.placed(DRIVER) != placed, decided, "{speed} {overlap}");
        assert_eq!(game.state(SECOND_RIDE) != target, decided);
    }
}

#[test]
fn two_fast_rides_cannot_drift_through_each_other() {
    const DRIFT: f32 = 1.4;
    let across = std::f32::consts::FRAC_PI_2;
    // One beside the other, one behind the other, and the same while both stand across the road.
    for (gap, drift, heading) in [
        ((0.0, 4.0), (0.0, -DRIFT), 0.0),
        ((-10.0, 0.0), (DRIFT, 0.0), 0.0),
        ((-6.0, 0.0), (DRIFT, 0.0), across),
    ] {
        for speed in [10.0_f32, 20.0, 30.0] {
            let mut game = Game::new(2);
            let start = Vec3::new(-300.0, -8.0, 0.0);
            let mut at = [start, Vec3::new(start.x + gap.0, start.y + gap.1, 0.0)];
            game.board(DRIVER, SECOND_RIDE);
            game.take_to(SECOND_RIDE, Vec3::new(-300.0, at[1].y, 0.0), 0.0);
            game.take_to(SECOND_RIDE, at[1], heading);
            game.idle(None);
            game.board(DRIVER, RIDE);
            let x = game.state(RIDE).position.x;
            game.take_to(RIDE, Vec3::new(x, -14.0, 0.0), 0.0);
            game.take_to(RIDE, Vec3::new(start.x, -14.0, 0.0), 0.0);
            game.take_to(RIDE, start, heading);
            game.board(OTHER, SECOND_RIDE);
            let placed = [DRIVER, OTHER].map(|driver| game.placed(driver));
            let mut goes = 0.0_f32;
            let decided = (0..400).any(|_| {
                goes = (goes + 0.25).min(speed);
                let drift = if goes < speed { (0.0, 0.0) } else { drift };
                let moves = [
                    Vec3::new(goes, 0.0, 0.0),
                    Vec3::new(goes + drift.0, drift.1, 0.0),
                ];
                let inputs = [(DRIVER, RIDE), (OTHER, SECOND_RIDE)];
                let inputs = [0, 1].map(|n| {
                    let (driver, ride) = inputs[n];
                    at[n].x += moves[n].x * TICK;
                    at[n].y += moves[n].y * TICK;
                    let placed = placed[n].expect("at the wheel");
                    let motion = Motion::new(placed, at[n], moves[n], heading, Lean::default())
                        .expect("finite");
                    game.input(driver, Some(ride), Some(motion))
                });
                game.step(&inputs);
                [DRIVER, OTHER].map(|driver| game.placed(driver)) != placed
            });
            assert!(decided, "{speed} {drift:?}");
            let (one, other) = (at[0], at[1]);
            let apart = (one.x - other.x).hypot(one.y - other.y);
            assert!(
                apart > WIDTH / 2.0 - DRIFT * TICK,
                "{speed} {drift:?}: {apart} m"
            );
        }
    }
}

#[test]
fn a_long_motion_jumps_over_no_ride_and_no_person() {
    for person in [false, true] {
        let mut game = Game::new(2);
        let target = game.state(SECOND_RIDE).position;
        let spot = if person {
            Vec3::new(target.x, -12.0, 0.0)
        } else {
            target
        };
        game.board(DRIVER, RIDE);
        game.take_to(RIDE, Vec3::new(spot.x - 7.0, spot.y, 0.0), 0.0);
        if person {
            let input = game.input(OTHER, None, None);
            game.simulation.enter(&input, spot);
        }
        game.wait(Some(RIDE), 9);
        let (own, placed) = (game.state(RIDE), game.placed(DRIVER));
        game.say(RIDE, ahead(&own, 14.0), Vec3::default(), 0.0);
        if person {
            assert_eq!(game.simulation.harms().len(), 1);
        } else {
            assert_ne!(game.placed(DRIVER), placed);
            assert!(game.state(RIDE).position.x < spot.x);
            assert!(speed(&game.state(SECOND_RIDE)) > 0.0);
        }
    }
}

#[test]
fn a_driver_who_lies_about_its_speed_does_the_harm_of_the_true_one() {
    let mut harms = Vec::new();
    for claimed in [30.0, 0.0] {
        let mut game = Game::new(1);
        game.board(DRIVER, RIDE);
        let spot = Vec3::new(40.0, -12.0, 0.0);
        game.take_to(RIDE, Vec3::new(-60.0, -12.0, 0.0), 0.0);
        if claimed > 0.0 {
            game.speed_up(RIDE, claimed, 6.0);
        }
        let input = game.input(OTHER, None, None);
        game.simulation.enter(&input, spot);
        while game.state(RIDE).position.x < 50.0 {
            let own = game.state(RIDE);
            game.say(RIDE, ahead(&own, 1.5), Vec3::new(claimed, 0.0, 0.0), 0.0);
            harms.extend(game.simulation.harms().iter().map(|harm| harm.harm));
        }
    }
    assert_eq!(harms, [100, 100]);

    // And one that claims to go fast on the spot does the harm of a slow one.
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    let spot = game.state(RIDE);
    let input = game.input(OTHER, None, None);
    game.simulation.enter(&input, ahead(&spot, 3.5));
    for tick in 1..60_u8 {
        let claimed = Vec3::new(f32::from(tick) * 0.3, 0.0, 0.0);
        game.say(RIDE, spot.position, claimed, 0.0);
    }
    game.say(RIDE, ahead(&spot, 1.4), Vec3::new(18.0, 0.0, 0.0), 0.0);
    assert!(game.player(OTHER).health.percent() > 50);
}

#[test]
fn a_ride_that_stays_on_someone_harms_them_once() {
    let mut game = Game::new(1);
    game.board(DRIVER, RIDE);
    let input = game.input(OTHER, None, None);
    game.simulation.enter(&input, game.state(RIDE).position);
    let mut harms = 0;
    for tick in 0..100 {
        let (goes, way) = (
            if tick % 2 == 0 { 3.1 } else { 2.9 },
            if tick / 4 % 2 == 0 { 1.0 } else { -1.0 },
        );
        let own = game.state(RIDE);
        let velocity = Vec3::new(goes * way, 0.0, 0.0);
        game.say(RIDE, ahead(&own, 0.15 * way), velocity, 0.0);
        harms += game.simulation.harms().len();
    }
    assert_eq!(harms, 1);
}

#[test]
fn a_ride_left_in_the_traffic_goes_home_after_two_minutes_however_often_it_is_pushed() {
    let mut game = queue(12);
    ram(&mut game, 30.0, 15.0);
    game.wait(Some(RIDE), 3 * SECOND);
    game.wait(None, 1);
    assert_eq!(game.player(DRIVER).aboard, None);
    assert!((game.state(RIDE).position.y - LANE).abs() < 0.5);
    game.wait(None, 121 * SECOND);
    assert!((game.state(RIDE).position.y - LANE).abs() > 1.0);
}

#[test]
fn a_ride_that_goes_back_waits_for_the_one_ahead_that_was_pushed_there() {
    let mut game = queue(12);
    let mut waiting: Vec<EntityState> = (0..12)
        .map(|number| game.state(EntityId(FIRST_RIDE + number)))
        .filter(|state| state.position.x < 0.0 && (state.position.y - LANE).abs() < 0.1)
        .collect();
    waiting.sort_by(|a, b| b.position.x.total_cmp(&a.position.x));
    ram(&mut game, 22.0, 16.0);
    for _ in 0..20 * SECOND {
        game.idle(Some(RIDE));
        let (first, second) = (game.state(waiting[0].id), game.state(waiting[1].id));
        assert!(clear_of(&first, &second), "{first:?} {second:?}");
    }
}

#[test]
fn a_driver_that_was_hit_and_stood_does_not_start_at_the_speed_of_the_crash() {
    let mut game = Game::new(2);
    let target = game.state(SECOND_RIDE).position;
    game.board(DRIVER, RIDE);
    game.board(OTHER, SECOND_RIDE);
    run_up(&mut game, target, 20.0);
    assert!(drive_into(&mut game));
    let hit = game.state(SECOND_RIDE).velocity;
    for _ in 0..6 * SECOND {
        let input = game.input(OTHER, Some(SECOND_RIDE), None);
        game.step(&[input]);
    }
    let rest = game.state(SECOND_RIDE);
    assert_eq!(speed(&rest), 0.0);
    let placed = game.placed(OTHER).expect("at the wheel");
    let motion = Motion::new(
        placed,
        ahead(&rest, hit.x * TICK),
        hit,
        0.0,
        Lean::default(),
    );
    let input = game.input(OTHER, Some(SECOND_RIDE), motion);
    game.step(&[input]);
    assert_eq!(game.state(SECOND_RIDE).position, rest.position);
}
