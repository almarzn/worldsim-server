//! The coordinator adjusts the zones, and the game keeps running if it dies.
//!
//! `worldsim-coordinator NATS [--least PLAYERS]`. A second one waits until the first one is gone.

use std::{
    error::Error,
    process::ExitCode,
    thread,
    time::{Duration, Instant},
};

use worldsim_bus::{Nats, NatsOptions, Place};
use worldsim_coordinator::{Coordinator, Limits, News, cost_of};
use worldsim_snapshots::{NatsStore, NatsStoreOptions};

const BUS: NatsOptions = NatsOptions {
    copies: 1,
    keep_for: Duration::from_mins(15),
    retry_after: Duration::from_millis(500),
    answer_within: Duration::from_secs(5),
};
const STORE: NatsStoreOptions = NatsStoreOptions {
    copies: 1,
    retry_after: Duration::from_millis(500),
};
const REST: Duration = Duration::from_millis(10);
const REPORT_EVERY: Duration = Duration::from_secs(10);
const USAGE: &str = "usage: worldsim-coordinator NATS [--least PLAYERS]\n\
                     It moves ground between the zones once the busiest one has as much to do as with this many players.";

fn options(mut arguments: impl Iterator<Item = String>) -> Option<(String, Limits)> {
    let address = arguments.next()?;
    let mut limits = Limits::default();
    while let Some(name) = arguments.next() {
        match name.as_str() {
            "--least" => {
                let least = arguments.next()?.parse().ok();
                limits.least = least.filter(|least: &f32| least.is_finite() && *least >= 0.0)?;
            }
            _ => return None,
        }
    }
    Some((address, limits))
}

#[expect(
    clippy::disallowed_methods,
    reason = "the program is where the real clock is read"
)]
fn run(address: &str, limits: Limits) -> Result<(), Box<dyn Error>> {
    let start = Instant::now();
    let bus = Nats::connect(&[address], BUS)?.zone(Place::Coordinator);
    let store = NatsStore::connect(&[address], STORE)?;
    let mut coordinator = Coordinator::new(bus, store, limits);
    let mut reported = Duration::ZERO;
    loop {
        let now = start.elapsed();
        match coordinator.step(now) {
            Some(News::Leads) => report("leads"),
            Some(News::Follows) => report("waits, for its lease is over"),
            Some(News::Drew) => report("drew a new map"),
            None => {}
        }
        if now.saturating_sub(reported) >= REPORT_EVERY {
            reported = now;
            let loads = coordinator.loads(now);
            let zones = loads.iter().map(|(zone, load)| {
                format!("{}: {:.0} in {} µs", zone.0, cost_of(load), load.tick)
            });
            report(&format!("loads {}", zones.collect::<Vec<_>>().join(", ")));
        }
        #[expect(clippy::disallowed_methods, reason = "nothing else to do")]
        thread::sleep(REST);
    }
}

#[expect(clippy::print_stderr, reason = "the figures of the program")]
fn report(line: &str) {
    eprintln!("coordinator: {line}");
}

fn main() -> ExitCode {
    let Some((address, limits)) = options(std::env::args().skip(1)) else {
        report(USAGE);
        return ExitCode::FAILURE;
    };
    if let Err(error) = run(&address, limits) {
        report(&error.to_string());
    }
    ExitCode::FAILURE
}
