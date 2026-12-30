//! Rides of two zones that run into each other (`proofs/crash`).

use worldsim_core::{KindId, RideState};
use worldsim_zone_server::Push;

use super::*;

const NONE: Faults = Faults::NONE;
/// Late and repeated, but nothing is lost so often that a push takes more than a second. Such a push moves nothing.
const LATE: Faults = Faults {
    lost: 5,
    repeated: 20,
    longest_delay: 4,
};

/// How far the middles of two rides are from each other when their ends meet, in meters.
fn long(one: &EntityState, other: &EntityState) -> f32 {
    f32::midpoint(grid::length_of(one.kind), grid::length_of(other.kind))
}

/// The two rides stand on one line, 30 m from the border on each side, and Ann is in the one of the west.
fn on_one_line(seed: u64, faults: Faults) -> (Game, [EntityId; 2]) {
    standing_at(seed, faults, [-30.0, 30.0])
}

/// Each zone has a ride there, on whichever side of the border.
fn standing_at(seed: u64, faults: Faults, places: [f32; 2]) -> (Game, [EntityId; 2]) {
    let mut game = Game::at(seed, faults, places.map(beside), places.map(beside), None);
    let rides = [WEST, EAST].map(|zone| game.ride_of(zone));
    assert!(rides[0] < rides[1], "the west decides");
    game.gets_in(0, rides[0]);
    (game, rides)
}

/// How deep the two are in each other, in meters. Below 0 if they are apart.
fn overlap(game: &Game, rides: [EntityId; 2]) -> Option<f32> {
    let [(_, one), (_, other)] = [game.get(rides[0])?, game.get(rides[1])?];
    Some(long(&one, &other) - (other.position.x - one.position.x))
}

/// Both drive until the first one feels the crash, then let go. Gives how deep they were in each other at most.
fn head_on(game: &mut Game, rides: [EntityId; 2]) -> f32 {
    let before = [0, 1].map(|client| game.clients[client].corrections);
    game.clients[0].way = 1.0;
    game.clients[1].way = -1.0;
    let mut deepest = f32::MIN;
    for _ in 0..30 * TICKS_PER_SECOND {
        game.tick();
        deepest = deepest.max(overlap(game, rides).unwrap_or(f32::MIN));
        for (client, before) in before.into_iter().enumerate() {
            if game.clients[client].corrections > before {
                game.clients[client].way = 0.0;
            }
        }
        if game.clients.iter().all(|client| client.way == 0.0) {
            game.wait(60);
            return deepest;
        }
    }
    panic!("they never met");
}

#[test]
fn two_drivers_of_two_zones_push_each_other_once() {
    let (mut game, rides) = on_one_line(1, NONE);
    game.gets_in(1, rides[1]);
    let deepest = head_on(&mut game, rides);
    let [(west, ann), (east, bob)] = rides.map(|ride| game.has(ride));
    assert_eq!((west, east), (WEST, EAST));
    assert_eq!(
        game.clients.each_ref().map(|client| client.corrections),
        [1, 1]
    );
    // At 15 m/s each.
    assert!(deepest < 1.5, "{deepest} m into each other");
    assert!(bob.position.x - ann.position.x > long(&ann, &bob), "apart");
}

#[test]
fn on_a_bad_bus_too() {
    let mut pushes = [0, 0];
    for seed in 0..20 {
        let (mut game, rides) = on_one_line(seed, BAD);
        game.gets_in(1, rides[1]);
        head_on(&mut game, rides);
        game.wait(40);
        let counts = game.clients.each_ref().map(|client| client.corrections);
        // The push of the second one can come so late that they still touch. Then both are pushed again.
        assert_eq!(counts[0], counts[1], "seed {seed}");
        for (all, count) in pushes.iter_mut().zip(counts) {
            *all += count;
        }
        let deep = overlap(&game, rides).expect("both");
        assert!(deep < 0.31, "seed {seed}: {deep} m into each other");
    }
    assert!(pushes[0] < 30, "{pushes:?} in 20 crashes");
}

/// The zone of the one that stands decides if its ride has the lowest ID, and the zone of the driver otherwise.
#[test]
fn a_ride_that_stands_in_the_other_zone_is_pushed() {
    for bob_drives in [false, true] {
        let (mut game, rides) = on_one_line(1, NONE);
        let (driver, stands) = if bob_drives {
            game.gets_out(0);
            game.gets_in(1, rides[1]);
            (1, rides[0])
        } else {
            (0, rides[1])
        };
        let before = game.has(stands).1.position.x;
        let way = if bob_drives { -1.0 } else { 1.0 };
        game.clients[driver].way = way;
        while game.clients[driver].corrections == 0 {
            game.tick();
            assert!(game.now < FIRST + 600, "it went through");
        }
        game.clients[driver].way = 0.0;
        game.wait(60);
        let moved = (game.has(stands).1.position.x - before) * way;
        assert!(moved > 1.0, "{moved} m");
        assert_eq!(game.clients[driver].corrections, 1);
    }
}

/// The two drive to and fro over the line, each as it likes, so they also meet while one is on its way to a zone.
#[test]
fn nobody_is_pushed_alone_nor_twice_while_they_change_zone() {
    let mut pushes = 0;
    for seed in 0..20 {
        let (mut game, rides) = on_one_line(seed, LATE);
        game.gets_in(1, rides[1]);
        let mut ways = [1.0, -1.0];
        for tick in 0..60 * TICKS_PER_SECOND {
            for client in 0..2 {
                let Some((_, own)) = game.get(rides[client]) else {
                    continue;
                };
                // The ground ends at 160 m, and it brakes over 50 m.
                if own.position.x.abs() > 80.0 {
                    ways[client] = -own.position.x.signum();
                }
                if tick % (170 + 40 * client as u64) == seed {
                    ways[client] = -ways[client];
                }
            }
            for (client, way) in game.clients.iter_mut().zip(ways) {
                client.way = way;
            }
            game.tick();
        }
        for client in &mut game.clients {
            client.way = 0.0;
        }
        game.wait(200);
        let counts = game.clients.each_ref().map(|client| client.corrections);
        pushes += counts[0];
        assert_eq!(counts[0], counts[1], "seed {seed}");
    }
    assert!(pushes > 40, "{pushes}");
}

/// One waits where the other one changes zone, 75 m past the line, so the crash falls right before, during or after that.
#[test]
fn a_crash_at_the_very_moment_of_a_change_of_zone_counts_once() {
    // A change of zone that takes more than half a second corrects the driver, crash or not.
    let faults = Faults { lost: 0, ..LATE };
    for (waits, side) in [(1, 1.0), (0, -1.0)] {
        for step in 0..16_u8 {
            let (mut game, rides) = on_one_line(step.into(), faults);
            game.gets_in(1, rides[1]);
            game.drives_to(waits, side * (76.0 + 0.5 * f32::from(step)));
            game.clients[1 - waits].way = side;
            while game.clients[1 - waits].corrections == 0 {
                game.tick();
                assert!(game.now < FIRST + 1000, "it went through");
            }
            game.clients[1 - waits].way = 0.0;
            game.wait(100);
            let counts = game.clients.each_ref().map(|client| client.corrections);
            assert_eq!(counts, [1, 1], "{side} {step}");
        }
    }
}

/// The one that is pushed goes over the place where it changes zone, so it takes along what is not over yet.
#[test]
fn a_crash_that_pushes_a_ride_into_the_other_zone_counts_once() {
    let faults = Faults { lost: 0, ..LATE };
    for (waits, side, places) in [(0, 1.0, [50.0, 20.0]), (1, -1.0, [-20.0, -50.0])] {
        let (mut crossed, mut again) = (0, 0);
        for step in 0..16_u8 {
            let (mut game, rides) = standing_at(step.into(), faults, places);
            game.gets_in(1, rides[1]);
            game.drives_to(waits, side * (71.0 + 0.25 * f32::from(step)));
            let zones = rides.map(|ride| game.has(ride).0);
            assert_eq!(zones, [WEST, EAST]);
            game.clients[1 - waits].way = side;
            while game.clients[1 - waits].corrections == 0 {
                game.tick();
                assert!(game.now < FIRST + 1000, "it went through");
            }
            game.clients[1 - waits].way = 0.0;
            game.wait(100);
            let counts = game.clients.each_ref().map(|client| client.corrections);
            // It stands still on its way to the zone, so the other one can catch up with it and crash again.
            assert_eq!(counts[0], counts[1], "{side} {step}");
            assert!(counts[0] <= 2, "{side} {step}: {counts:?}");
            again += counts[0] - 1;
            crossed += u32::from(game.has(rides[0]).0 == game.has(rides[1]).0);
        }
        assert!(crossed > 8, "{crossed} of 16 changed zone");
        assert!(again < 6, "{again} more in 16 crashes");
    }
}

fn input(entity: EntityId, now: u64, ride: EntityId) -> Input {
    Input {
        entity,
        connection: 1,
        sequence: u32::try_from(now).expect("small"),
        seen: Tick(now),
        wish: Wish::STAY,
        shots: Shots::NONE,
        board: Some(Board::In(ride)),
        motion: None,
    }
}

/// The driver takes the ride along to the next server, whose first tick with it is `now`.
fn goes(from: &mut Simulation, to: &mut Simulation, who: EntityId, now: u64) {
    let (traveller, drives) = from.release(who).expect("a driver");
    Kernel::step(to, Tick(now - 1), &[]);
    to.admit(who, traveller, drives);
}

/// `broken-forgets-pending` and `broken-forgets-push` of the model, with a push that takes longer than the changes of
/// zone.
#[test]
fn what_is_not_over_yet_goes_with_each_ride() {
    let zones = |x: f32, server: u32, driver: EntityId| {
        let mut first = kernel_at(Tick(FIRST), flat(x, 0.0), server, |_| true);
        let ride = first.walkers().next().expect("a ride").state;
        first.enter(&input(driver, FIRST, ride.id), ride.position);
        Kernel::step(
            &mut first,
            Tick(FIRST + 1),
            &[input(driver, FIRST, ride.id)],
        );
        let next = kernel_at(Tick(FIRST), flat(x, 80.0), server + 10, |_| true);
        (first, next, ride)
    };
    let (mut west, mut north, ann) = zones(-30.0, 1, ANN);
    let (mut east, mut south, bob) = zones(30.0, 2, BOB);
    let into_ann = EntityState {
        position: flat(ann.position.x + 3.9, ann.position.y),
        velocity: flat(-10.0, 0.0),
        ..bob
    };
    let drives = |driver: EntityId, ride: &EntityState, now: u64| [input(driver, now, ride.id)];

    west.show(Tick(FIRST + 1), &[into_ann]);
    Kernel::step(&mut west, Tick(FIRST + 2), &drives(ANN, &ann, FIRST + 1));
    let pushes = west.take_pushes();
    let [push] = pushes[..] else {
        panic!("one crash: {pushes:?}");
    };
    assert_eq!((push.by, push.target), (ann.id, bob.id));
    goes(&mut west, &mut north, ANN, FIRST + 3);
    north.show(Tick(FIRST + 2), &[into_ann]);
    Kernel::step(&mut north, Tick(FIRST + 3), &drives(ANN, &ann, FIRST + 2));
    assert_eq!(north.take_pushes(), [push], "the same, and no other");

    let placed = |zone: &Simulation| {
        let mut players = zone.walkers().filter(|walker| walker.state.id == BOB);
        let own = players.next().expect("a driver");
        own.controlled.expect("a player").placed
    };
    assert!(east.push(push));
    Kernel::step(&mut east, Tick(FIRST + 3), &drives(BOB, &bob, FIRST + 2));
    assert_eq!(placed(&east), Some(Tick(FIRST + 3)));
    goes(&mut east, &mut south, BOB, FIRST + 4);
    assert!(south.push(push));
    Kernel::step(&mut south, Tick(FIRST + 4), &drives(BOB, &bob, FIRST + 3));
    assert_eq!(placed(&south), Some(Tick(FIRST + 3)), "once");
    assert!(!east.push(push), "the ride has left");
}

/// They ran into each other in one zone. The next zone of one of them has a picture of the other from before that.
#[test]
fn a_crash_in_one_zone_is_over_in_the_next_one_too() {
    let mut west = kernel_at(Tick(FIRST), flat(-30.0, 0.0), 1, |_| true);
    let ann = west.walkers().next().expect("a ride").state;
    west.enter(&input(ANN, FIRST, ann.id), ann.position);
    Kernel::step(&mut west, Tick(FIRST + 1), &[input(ANN, FIRST, ann.id)]);
    let mut north = kernel_at(Tick(FIRST), flat(-30.0, 80.0), 3, |_| true);
    let bob = EntityId(FIRST_PARKED + (2 << 32));
    let mut record = west.ride(ann.id).expect("a ride");
    record.position.x += 3.5;
    record.home = None;
    assert!(west.stand(bob, &record, false));
    Kernel::step(&mut west, Tick(FIRST + 2), &[input(ANN, FIRST + 1, ann.id)]);
    let state = |x: f32| EntityState {
        id: bob,
        position: flat(x, record.position.y),
        ..ann
    };
    let now = west.ride(ann.id).expect("a ride").position.x;
    assert!(now < ann.position.x, "pushed");
    goes(&mut west, &mut north, ANN, FIRST + 3);
    north.show(Tick(FIRST + 1), &[state(record.position.x)]);
    Kernel::step(
        &mut north,
        Tick(FIRST + 3),
        &[input(ANN, FIRST + 2, ann.id)],
    );
    assert_eq!(north.take_pushes(), []);
    north.show(Tick(FIRST + 3), &[state(now + 3.5)]);
    Kernel::step(
        &mut north,
        Tick(FIRST + 4),
        &[input(ANN, FIRST + 3, ann.id)],
    );
    assert_eq!(north.take_pushes().len(), 1, "a new one");
}

#[test]
fn the_traffic_brakes_for_a_ride_of_another_zone_and_can_be_hit_by_it() {
    let start = flat(0.0, 0.0);
    let mut world = still_world(&[]);
    world.start = start;
    world.lanes = loop_from(start);
    let mut zone = Simulation::new(world, walker(), Tick(FIRST))
        .inhabited(Box::new(Roads), 0)
        .with_traffic(loop_from(start), 1);
    let own = |zone: &Simulation| zone.walkers().next().expect("a ride").state;
    let mut now = FIRST;
    let mut shows = |zone: &mut Simulation, y: f32, speed: f32| {
        let other = EntityState {
            id: EntityId(FIRST_PARKED + 7),
            // Along the lane from the south to the north, on the east side.
            position: flat(20.0, y),
            velocity: flat(0.0, speed),
            heading: std::f32::consts::FRAC_PI_2,
            ..own(zone)
        };
        zone.show(Tick(now), &[other]);
        now += 1;
        Kernel::step(zone, Tick(now), &[]);
        other
    };
    for _ in 0..60 * TICKS_PER_SECOND {
        let other = shows(&mut zone, 85.0, 0.0);
        let state = own(&zone);
        let far = (state.position.x - 20.0).hypot(state.position.y - 85.0);
        assert!(far > long(&state, &other), "{far} m, through the other one");
        assert_eq!(zone.take_pushes(), []);
    }
    let waits = own(&zone);
    assert_eq!(waits.velocity, Vec3::default());
    assert!((waits.position.x - 20.0).abs() < 0.1, "{waits:?}");
    // The other one backs into it.
    let mut pushes = Vec::new();
    for step in 0..60_u8 {
        let y = 85.0 - 0.5 * f32::from(step);
        shows(&mut zone, y, -10.0);
        pushes.extend(zone.take_pushes());
        if !pushes.is_empty() {
            break;
        }
    }
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].by, waits.id);
    assert!(own(&zone).velocity.y < -2.0, "it is pushed back");
}

/// Whoever dies, the two are still there and crash like before. In between, one of them can be pushed alone.
#[test]
fn rides_still_crash_after_servers_died_in_the_middle() {
    let mut again = 0;
    for seed in 0..20 {
        let (mut game, rides) = on_one_line(seed, BAD);
        game.gets_in(1, rides[1]);
        // Saved where it is now.
        game.wait(60);
        game.clients[0].way = 1.0;
        game.clients[1].way = -1.0;
        while game.clients[0].corrections == 0 {
            game.tick();
        }
        game.wait(seed % 7);
        let zone = if seed % 2 == 0 { WEST } else { EAST };
        game.dies(zone);
        // Its driver gets in again by itself.
        game.clients[0].way = 0.0;
        game.clients[1].way = 0.0;
        game.wait(200);
        // The driver and its ride are not saved at the same moment, so it can come back too far from it to get in.
        if game.clients.iter().any(|client| client.ride.is_none()) {
            continue;
        }
        again += 1;
        for (client, x) in [(0, -40.0), (1, 40.0)] {
            game.drives_to(client, x);
        }
        let before = game.clients.each_ref().map(|client| client.corrections);
        head_on(&mut game, rides);
        game.wait(40);
        let after = game.clients.each_ref().map(|client| client.corrections);
        let pushes = [after[0] - before[0], after[1] - before[1]];
        assert!(
            pushes[0] == pushes[1] && pushes[0] > 0,
            "seed {seed}: {pushes:?}"
        );
        let deep = overlap(&game, rides).expect("both");
        assert!(deep < 0.31, "seed {seed}: {deep} m into each other");
    }
    assert!(again >= 10, "{again}");
}

/// Where a ride is and how fast it goes, along x and y.
type Slides = ([f32; 2], [f32; 2]);

/// Rides without drivers slide into each other, each on the server that its number says. States and pushes take
/// one tick to the other servers, but for the pushes of the first ride, which take `late`. Gives where the rides come to rest.
fn pile_up(rides: &[Slides], servers: &[usize], late: u64) -> Vec<Vec3> {
    let count = servers.iter().max().expect("a server") + 1;
    let model = kernel_at(Tick(FIRST), flat(0.0, 0.0), 1, |_| true);
    let model = model.ride(model.walkers().next().expect("a ride").state.id);
    let model = model.expect("a ride");
    let empty = |_| Simulation::new(still_world(&[]), walker(), Tick(FIRST));
    let mut zones: Vec<Simulation> = (0..count)
        .map(empty)
        .map(|zone| zone.inhabited(Box::new(Roads), 0))
        .collect();
    let id = |number: usize| EntityId(FIRST_PARKED + number as u64);
    let start = FIRST + 5;
    let mut pushes: Vec<(u64, usize, Push)> = Vec::new();
    for (number, (&([x, y], [east, north]), &server)) in rides.iter().zip(servers).enumerate() {
        let mut record = model.clone();
        (record.position, record.heading, record.home) = (flat(x, y), 0.0, None);
        assert!(zones[server].stand(id(number), &record, false));
        let before = RideState {
            kind: KindId::default(),
            position: record.position,
            velocity: Vec3::default(),
            heading: 0.0,
            lean: Lean::default(),
        };
        let after = RideState {
            velocity: flat(east, north),
            ..before
        };
        // Nothing but a push sets a ride in motion that has no driver, once its zone has shown it.
        let first = Push {
            by: EntityId(1),
            target: id(number),
            decided: Tick(start),
            seen: Tick(start),
            before,
            after,
        };
        if after.velocity != before.velocity {
            pushes.push((start, server, first));
        }
    }
    let mut ends = Vec::new();
    for now in FIRST + 1..FIRST + 200 {
        let states = |zone: &Simulation| -> Vec<EntityState> {
            zone.walkers().map(|walker| walker.state).collect()
        };
        let shown: Vec<_> = zones.iter().map(states).collect();
        for (to, zone) in zones.iter_mut().enumerate() {
            for (_, states) in shown.iter().enumerate().filter(|&(from, _)| from != to) {
                zone.show(Tick(now - 1), states);
            }
        }
        for &(_, from, push) in pushes.iter().filter(|(due, ..)| *due == now) {
            let to = servers[usize::try_from(push.target.0 - FIRST_PARKED).expect("small")];
            assert!(zones[to].push(push));
            zones[from].answered(&push, Tick(now));
        }
        for (from, zone) in zones.iter_mut().enumerate() {
            Kernel::step(zone, Tick(now), &[]);
            let new = zone.take_pushes().into_iter();
            for push in new {
                // Only those of the first ride are late, so they can come in any order.
                let takes = if push.by == id(0) { late } else { 1 };
                pushes.push((now + takes, from, push));
            }
        }
        let all = || zones.iter().flat_map(states);
        ends = (0..rides.len())
            .map(|number| all().find(|state| state.id == id(number)))
            .map(|state| state.expect("a ride").position)
            .collect();
    }
    ends
}

/// The rides end about where they do if one server has them all, and never in each other.
#[test]
fn several_rides_pile_up_across_the_line_as_in_one_zone() {
    let still = [0.0, 0.0];
    let scenes: [(&str, [Slides; 3], [usize; 3]); 5] = [
        // The first one pushes the second one, which slides into the third one.
        (
            "in a row",
            [
                ([-7.0, 0.0], [12.0, 0.0]),
                ([0.0, 0.0], still),
                ([5.0, 0.0], still),
            ],
            [0, 1, 1],
        ),
        // The last one bounces off the first one, so it never gets to the one behind.
        (
            "behind",
            [
                ([0.0, 0.0], still),
                ([-4.6, 0.0], still),
                ([7.0, 0.0], [-12.0, 0.0]),
            ],
            [0, 0, 1],
        ),
        // Two rides of one zone hit it, then two of two zones.
        (
            "from two sides",
            [
                ([-7.0, 0.0], [12.0, 0.0]),
                ([0.0, -5.0], [0.0, 12.0]),
                ([0.0, 0.0], still),
            ],
            [0, 0, 1],
        ),
        (
            "from two zones",
            [
                ([-7.0, 0.0], [12.0, 0.0]),
                ([3.0, -6.0], [0.0, 12.0]),
                ([0.0, 0.0], still),
            ],
            [0, 1, 2],
        ),
        // The first one pushes the last one in front of the second one.
        (
            "into the way",
            [
                ([-7.0, 0.0], [20.0, 0.0]),
                ([5.2, -4.6], [0.0, 12.0]),
                ([0.0, 0.0], still),
            ],
            [0, 0, 1],
        ),
    ];
    for (name, rides, servers) in scenes {
        let one = pile_up(&rides, &[0; 3], 1);
        for late in [1, 2, 3, 4, 8] {
            let several = pile_up(&rides, &servers, late);
            for (one, several) in one.iter().zip(&several) {
                let far = (one.x - several.x).hypot(one.y - several.y);
                assert!(far < 1.0, "{name}, {late} ticks late: {far} m, {several:?}");
            }
        }
    }
}
