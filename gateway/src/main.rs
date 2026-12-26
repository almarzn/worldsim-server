//! A player connects to a gateway, never to a zone.
//!
//! `worldsim-gateway [players address] [zone address,..] [most players]`

use std::{
    env,
    error::Error,
    fs::File,
    io::Read,
    net::SocketAddr,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use worldsim_gateway::{Config, Gateway};
use worldsim_network::Udp;

/// How long the program rests between two steps.
const REST: Duration = Duration::from_millis(1);
const REPORT_EVERY: Duration = Duration::from_secs(10);

#[expect(
    clippy::disallowed_methods,
    reason = "the program is where the gateway gets its clock"
)]
#[expect(clippy::print_stderr, reason = "the figures of the program")]
fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = env::args().skip(1);
    let mut next = |default: &str| arguments.next().unwrap_or_else(|| default.to_owned());
    let listen: SocketAddr = next("0.0.0.0:7400").parse()?;
    let zones: Vec<SocketAddr> = next("127.0.0.1:4100")
        .split(',')
        .map(str::parse)
        .collect::<Result<_, _>>()?;
    let most_players = next("5000").parse()?;

    let mut players = Udp::bind(listen)?;
    // A socket of its own, so that players cannot fill the buffer that the states arrive in.
    let mut zone_side = Udp::bind(SocketAddr::new(
        match zones.first() {
            Some(first) if zones.iter().all(|zone| zone.ip().is_loopback()) => first.ip(),
            _ => [0, 0, 0, 0].into(),
        },
        0,
    ))?;
    let mut gateway = Gateway::new(
        Config {
            zones: zones.clone(),
            most_players,
            threads: thread::available_parallelism()?.get(),
        },
        system_random()?,
    );
    if let Some(small) = players.small_buffers().or(zone_side.small_buffers()) {
        eprintln!("gateway: warning: {small}");
    }
    eprintln!("gateway: players on {listen}, zones at {zones:?}");

    // Unix time when the program starts, then a steady clock: it never goes back.
    let started = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let clock = Instant::now();
    let mut reported = Duration::ZERO;
    let mut worst = Duration::ZERO;
    loop {
        let before = clock.elapsed();
        gateway.step(started + before, &mut players, &mut zone_side);
        let after = clock.elapsed();
        worst = worst.max(after.saturating_sub(before));
        if after.saturating_sub(reported) >= REPORT_EVERY {
            eprintln!(
                "gateway: {} players, {} entities, longest step {worst:?}",
                gateway.players(),
                gateway.entities(),
            );
            reported = after;
            worst = Duration::ZERO;
        }
        thread::sleep(REST);
    }
}

/// Numbers that nobody can guess, from the operating system.
#[expect(
    clippy::panic,
    reason = "sessions that can be guessed are worse than a stopped gateway"
)]
fn system_random() -> std::io::Result<impl FnMut() -> u64> {
    let mut source = std::io::BufReader::new(File::open("/dev/urandom")?);
    Ok(move || {
        let mut bytes = [0; 8];
        if let Err(error) = source.read_exact(&mut bytes) {
            panic!("no random numbers from the system: {error}");
        }
        u64::from_le_bytes(bytes)
    })
}
