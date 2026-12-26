//! Connects the police module to the bus. If the module crashes, this program stops alone, with an error.

use std::{
    collections::BTreeMap,
    process::ExitCode,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use worldsim_bus::{Nats, NatsOptions, Reader};
use worldsim_urban_police::{CaseNumber, Level, Police};
use worldsim_world_messages::Timestamp;

const USAGE: &str = "usage: police [--nats ADDRESS] [--copies N]";
/// Between two runs of the module.
const EVERY: Duration = Duration::from_millis(100);

struct Options {
    nats: String,
    /// How many servers keep each message.
    copies: usize,
}

fn options(mut args: impl Iterator<Item = String>) -> Option<Options> {
    let mut options = Options {
        nats: "127.0.0.1:4222".to_owned(),
        copies: 1,
    };
    while let Some(flag) = args.next() {
        let value = args.next()?;
        match flag.as_str() {
            "--nats" => options.nats = value,
            "--copies" => options.copies = value.parse().ok()?,
            _ => return None,
        }
    }
    Some(options)
}

#[expect(
    clippy::disallowed_methods,
    reason = "the program is where the real clock is read"
)]
fn now() -> Result<Timestamp, std::time::SystemTimeError> {
    let since = SystemTime::now().duration_since(UNIX_EPOCH)?;
    Ok(Timestamp(
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX),
    ))
}

#[expect(
    clippy::disallowed_methods,
    reason = "the program is where the real clock is waited on"
)]
fn run(options: &Options) -> Result<(), Box<dyn std::error::Error>> {
    let nats = Nats::connect(
        &[&options.nats],
        NatsOptions {
            copies: options.copies,
            keep_for: Duration::from_mins(15),
            retry_after: Duration::from_millis(500),
            answer_within: Duration::from_secs(5),
        },
    )?;
    let started = now()?;
    let mut bus = nats.world(
        Reader::Since(started.before(Police::REMEMBERS)),
        &Police::filters(),
    );
    let mut police = Police::new(started);
    let mut shown = BTreeMap::new();
    let mut caught_up = false;
    let mut unreadable = 0;
    report(&format!("connected to {}", options.nats));
    loop {
        police.run(&mut bus, now()?);
        // While it catches up, the cases are still being rebuilt.
        if police.is_caught_up() {
            if !caught_up {
                caught_up = true;
                report("caught up");
            }
            print_changes(&police, &mut shown);
        }
        if police.unreadable() != unreadable {
            unreadable = police.unreadable();
            report(&format!("{unreadable} messages could not be read so far"));
        }
        thread::sleep(EVERY);
    }
}

/// A line for each case that opened, changed level or closed since the last call.
fn print_changes(police: &Police, shown: &mut BTreeMap<CaseNumber, Level>) {
    let open: BTreeMap<CaseNumber, Level> = police
        .cases()
        .map(|case| (case.number, case.level))
        .collect();
    for case in police.cases() {
        match shown.get(&case.number) {
            None => report(&format!(
                "{} opened, {:?}, look {}, {} officers",
                case.number,
                case.level,
                case.sighting.look,
                case.officers.len()
            )),
            Some(level) if *level != case.level => report(&format!(
                "{} is now {:?}, {} officers",
                case.number,
                case.level,
                case.officers.len()
            )),
            Some(_) => {}
        }
    }
    for number in shown.keys().filter(|number| !open.contains_key(number)) {
        report(&format!("{number} closed"));
    }
    *shown = open;
}

#[expect(clippy::print_stderr, reason = "what the program has to say")]
fn report(line: &str) {
    eprintln!("police: {line}");
}

fn main() -> ExitCode {
    let Some(options) = options(std::env::args().skip(1)) else {
        report(USAGE);
        return ExitCode::FAILURE;
    };
    match run(&options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report(&error.to_string());
            ExitCode::FAILURE
        }
    }
}
