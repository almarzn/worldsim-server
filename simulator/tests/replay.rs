//! The programs keep their promises whatever crashes, and the bench gives the same run for the same seed.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::time::Duration;

use worldsim_simulator::bench::{Accident, Outcome, Replay, open_ground};
use worldsim_zone_server::Body;

fn run(seed: u64, seconds: u64) -> Outcome {
    let replay = Replay {
        players: 12,
        lasts: Duration::from_secs(seconds),
        body: Body::new(0.4, 1.8, 4.0).unwrap(),
        seed,
    };
    replay.run(open_ground).unwrap()
}

/// `mise run bench replay` runs longer ones, with more players.
#[test]
fn whatever_crashes_nobody_is_lost_or_in_two_places_or_back_too_far() {
    let outcomes: Vec<Outcome> = (1..=6).map(|seed| run(seed, 90)).collect();
    for (seed, outcome) in (1..).zip(&outcomes) {
        assert!(outcome.passes(), "seed {seed}: {outcome}");
    }
    // They all happened, and players did come back.
    for accident in [
        Accident::ZoneDies,
        Accident::ZoneCutOff,
        Accident::ZoneStalls,
        Accident::GatewayDies,
        Accident::StoreStops,
    ] {
        let happened = |outcome: &Outcome| outcome.accidents.contains_key(&accident);
        assert!(outcomes.iter().any(happened), "{accident:?}");
    }
    assert!(outcomes.iter().all(|outcome| outcome.brought_back > 0));
}

#[test]
fn the_same_seed_gives_the_same_run_and_another_seed_another_one() {
    let first = run(7, 50);
    assert_eq!(run(7, 50), first);
    assert_ne!(run(8, 50).fingerprint, first.fingerprint);
}
