//! The traffic between zones, on a real NATS server.

use std::{
    io::{self, Write},
    thread,
    time::Duration,
};

use worldsim_bus::{Nats, NatsOptions, Place};
use worldsim_core::ZoneId;
use worldsim_simulator::{
    bench::{Heard, Spread, Traffic, ZoneTraffic},
    wall::Wall,
};

use crate::{Outcome, options::Options};

/// Those of production, except for the copies: this is one server.
const OPTIONS: NatsOptions = NatsOptions {
    copies: 1,
    keep_for: Duration::from_mins(10),
    retry_after: Duration::from_millis(500),
    answer_within: Duration::from_secs(5),
};
const ROUND: Duration = Duration::from_micros(500);
/// Everyone listens before anyone speaks, or the first ghosts would count as lost.
const SETTLE: Duration = Duration::from_secs(1);
/// After the last tick, for what is still on its way.
const DRAIN: Duration = Duration::from_secs(5);
/// Out of 100 ghosts. A few may be lost, but not a neighbor who goes away for seconds.
const MOST_LOST: u64 = 1;
/// A zone this late for its tick measures the machine, not the bus, in milliseconds.
const TOO_LATE: f64 = 10.0;

pub(crate) fn load(mut options: Options) -> Outcome {
    let server: String = options.or("nats", "127.0.0.1:4222".to_owned())?;
    let players: u32 = options.or("players", 10_000)?;
    let zones: u16 = options.or("zones", 16)?;
    let scales: Vec<f64> = options.list("scales", "0.5,1,2")?;
    let lasts = options.seconds("seconds", 10)?;
    options.done()?;

    let mut out = io::stdout();
    writeln!(
        out,
        "{:>7} {:>5} {:>9} {:>8}  {:>18}  {:>18}  {:>18}  {:>10}  {:>8}",
        "players",
        "zones",
        "messages",
        "MB/s",
        "ghosts p50/p99/max",
        "sure p50/p99/max",
        "answer p50/p99/max",
        "lost",
        "late p99"
    )?;
    let mut all_arrive = true;
    for scale in scales {
        // As many players per zone at each scale: what grows is the world.
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a cast stops at the limits of the type"
        )]
        let traffic = Traffic::of(
            (f64::from(players) * scale).round() as u32,
            (f64::from(zones) * scale).round() as u16,
        );
        let (heard, unanswered) = run(&server, traffic, lasts)?;
        let lost = heard.ghosts_sent.saturating_sub(heard.ghosts.count());
        let missing = heard
            .must_arrive_sent
            .saturating_sub(heard.must_arrive.count());
        let messages = heard.ghosts_sent + heard.must_arrive_sent;
        let seconds = lasts.as_secs_f64();
        #[expect(clippy::cast_precision_loss, reason = "a figure to read")]
        let (rate, bytes) = (messages as f64 / seconds, heard.bytes_sent as f64 / seconds);
        writeln!(
            out,
            "{:>7} {:>5} {:>7.0}/s {:>8.1}  {:>18}  {:>18}  {:>18}  {:>10}  {:>5.1} ms{}",
            traffic.players,
            traffic.zones,
            rate,
            bytes / 1e6,
            times(&heard.ghosts),
            times(&heard.must_arrive),
            times(&heard.acknowledged),
            format!("{lost}+{missing}"),
            heard.late.percentile(99),
            if heard.late.percentile(99) > TOO_LATE {
                "  this machine is too busy to tell"
            } else {
                ""
            },
        )?;
        all_arrive &= missing == 0 && unanswered == 0;
        if lost * 100 > heard.ghosts_sent * MOST_LOST {
            writeln!(out, "FAIL: more than {MOST_LOST}% of the ghosts are lost")?;
            all_arrive = false;
        }
    }
    writeln!(
        out,
        "times in ms. sure: handovers and hits, which must arrive. answer: until their acknowledgment.\n\
         lost: ghosts, which may be, then handovers and hits, which may not"
    )?;
    Ok(all_arrive)
}

fn times(spread: &Spread) -> String {
    format!(
        "{:.1}/{:.1}/{:.0}",
        spread.percentile(50),
        spread.percentile(99),
        spread.most()
    )
}

/// Each zone has a connection and a thread of its own, as if it were a program.
fn run(
    server: &str,
    traffic: Traffic,
    lasts: Duration,
) -> Result<(Heard, usize), Box<dyn std::error::Error>> {
    let connections: Vec<Nats> = (0..traffic.zones)
        .map(|_| Nats::connect(&[server], OPTIONS))
        .collect::<Result<_, _>>()?;
    let layout = traffic.layout()?;
    let wall = Wall::start();
    let results: Vec<Result<(Heard, usize), String>> = thread::scope(|scope| {
        let zones: Vec<_> = (0..)
            .zip(&connections)
            .map(|(zone, nats)| {
                let layout = &layout;
                scope.spawn(move || {
                    let bus = nats.zone(Place::Zone(ZoneId(zone)));
                    // Zones do not tick at the same instant.
                    let phase = Duration::from_millis(50) * zone / u32::from(traffic.zones);
                    let start = SETTLE + phase;
                    let mut program = ZoneTraffic::new(bus, ZoneId(zone), layout, traffic, start);
                    loop {
                        let now = wall.now();
                        let sends = now >= start && now < start + lasts;
                        program
                            .update(now, sends)
                            .map_err(|error| error.to_string())?;
                        let done = now >= start + lasts + Duration::from_secs(1)
                            && program.unanswered() == 0;
                        if done || now >= start + lasts + DRAIN {
                            break;
                        }
                        Wall::pause(ROUND);
                    }
                    let unanswered = program.unanswered();
                    Ok((program.heard(), unanswered))
                })
            })
            .collect();
        zones
            .into_iter()
            .map(|zone| zone.join().unwrap_or_else(|_| Err("a zone failed".into())))
            .collect()
    });
    let (mut all, mut unanswered) = (Heard::default(), 0);
    for result in results {
        let (heard, left) = result?;
        all.merge(&heard);
        unanswered += left;
    }
    Ok((all, unanswered))
}
