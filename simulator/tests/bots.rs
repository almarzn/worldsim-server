//! Bots against a stand-in server on a network in memory.

#![expect(
    clippy::unwrap_used,
    reason = "a test helper that fails, fails the test"
)]

mod play_support;

use std::{collections::BTreeSet, convert::Infallible, net::SocketAddr, time::Duration};

use play_support::{Server, TOP_SPEED};
use worldsim_core::EntityId;
use worldsim_network::{Faults, MemoryNetwork};
use worldsim_simulator::bots::{Figures, Settings, Swarm, Walker};

fn address(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

const STEP: Duration = Duration::from_millis(10);

/// Every position of every bot, every second, then the figures.
fn run(seed: u64, count: u32, seconds: u64, faults: Faults) -> (Vec<(i32, i32)>, Figures) {
    let network = MemoryNetwork::new(7, faults);
    let mut server = Server::new(network.socket(address(1)));
    let settings = Settings {
        gateways: vec![address(1)],
        first_entity: 100,
        seed,
        radius: 30.0,
        per_second: 100,
    };
    let Ok(mut swarm) = Swarm::new(&settings, 0..count, |number| {
        Ok::<_, Infallible>(network.socket(address(1000 + u16::try_from(number).unwrap())))
    });
    let mut trace = Vec::new();
    let mut now = Duration::ZERO;
    while now < Duration::from_secs(seconds) {
        now += STEP;
        network.advance(now);
        server.update(now);
        swarm.update(now);
        if now.as_millis().is_multiple_of(1000) {
            for number in 0..count {
                if let Some(position) = server.position(EntityId(100 + u64::from(number))) {
                    #[expect(clippy::cast_possible_truncation, reason = "a few tens of meters")]
                    trace.push(((position.x * 100.0) as i32, (position.y * 100.0) as i32));
                }
            }
        }
    }
    (trace, swarm.figures(now))
}

#[test]
fn bots_connect_walk_apart_and_stay_near_where_they_appeared() {
    let (trace, figures) = run(1, 20, 30, Faults::NONE);
    assert_eq!((figures.bots, figures.connected), (20, 20));
    assert_eq!(figures.time_to_connect.len(), 20);
    assert!(
        figures.time_to_connect(100).unwrap() < Duration::from_millis(100),
        "{figures}"
    );
    // 20 states per second, less the start.
    let states = figures.per_player_second(figures.states);
    assert!((17.0..=20.0).contains(&states), "{figures}");
    assert!(
        figures.longest_gap <= Duration::from_millis(100),
        "{figures}"
    );
    assert_eq!(figures.in_sight, 20 * 19);
    assert_eq!(figures.slowest_round, STEP);
    assert!(figures.received > figures.sent, "{figures}");
    let places: BTreeSet<_> = trace.iter().rev().take(20).collect();
    assert_eq!(places.len(), 20, "they do not all go to the same place");
    let furthest = trace
        .iter()
        .map(|&(x, y)| f64::from(x).hypot(f64::from(y)) / 100.0)
        .fold(0.0, f64::max);
    let reach = 30.0 + f64::from(TOP_SPEED);
    assert!((10.0..reach).contains(&furthest), "{furthest}");
}

#[test]
fn bots_keep_going_when_the_network_loses_and_delays() {
    let faults = Faults {
        lost: 10,
        repeated: 5,
        longest_delay: Duration::from_millis(80),
    };
    let (_, figures) = run(1, 10, 20, faults);
    assert_eq!(figures.connected, 10, "{figures}");
    assert!(
        figures.per_player_second(figures.states) > 14.0,
        "{figures}"
    );
}

/// The goals of a walker that is moved where it wants to go.
fn walk(seed: u64, step: Duration) -> Vec<(i32, i32)> {
    let mut walker = Walker::new(seed, 40.0);
    let (mut x, mut y) = (0.0_f32, 0.0_f32);
    let mut places = Vec::new();
    let mut now = Duration::ZERO;
    while now < Duration::from_secs(120) {
        now += step;
        let wish = walker.wish(now, Some((x, y)));
        x += wish.east() * TOP_SPEED * step.as_secs_f32();
        y += wish.north() * TOP_SPEED * step.as_secs_f32();
        if now.as_millis().is_multiple_of(10_000) {
            #[expect(clippy::cast_possible_truncation, reason = "a few tens of meters")]
            places.push((x.round() as i32, y.round() as i32));
        }
    }
    places
}

#[test]
fn the_same_seed_makes_the_same_decisions_and_another_seed_others() {
    let step = Duration::from_millis(50);
    assert_eq!(walk(3, step), walk(3, step));
    assert_ne!(walk(3, step), walk(4, step));
    assert_eq!(run(5, 3, 30, Faults::NONE).0, run(5, 3, 30, Faults::NONE).0);
}

#[test]
fn a_walker_against_a_wall_changes_its_mind() {
    let mut walker = Walker::new(1, 40.0);
    let mut wishes = BTreeSet::new();
    // It never moves, whatever it wishes.
    for tick in 0..1200_u32 {
        let wish = walker.wish(Duration::from_millis(50) * tick, Some((0.0, 0.0)));
        #[expect(clippy::cast_possible_truncation, reason = "a wish is at most 1")]
        wishes.insert((
            (wish.east() * 1000.0) as i32,
            (wish.north() * 1000.0) as i32,
        ));
    }
    // A minute holds at least 2 s of patience for each of many goals.
    assert!(wishes.len() >= 15, "{}", wishes.len());
}
