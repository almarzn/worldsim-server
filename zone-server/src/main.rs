//! Whatever reacts in milliseconds stays in the zone server: positions, sight, shots.

use std::{
    fs::File,
    io::{self, Read},
    net::{SocketAddr, UdpSocket},
    num::NonZeroUsize,
    process::ExitCode,
    sync::mpsc::{Receiver, RecvTimeoutError, sync_channel},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use worldsim_core::ZoneId;
use worldsim_network::{Datagrams, MAX_DATAGRAM, ask_for_room, send_at_once};
use worldsim_snapshots::NatsStore;
use worldsim_zone_server::{Body, Figures, Keeper, Pace, Server, Simulation, load_world};

const USAGE: &str = "usage: worldsim-zone-server [--listen ADDRESS] [--world test|FILE] [--threads N] \
     [--nats ADDRESS] [--copies N]";
/// The world is one zone for now.
const THE_ZONE: ZoneId = ZoneId(0);
/// Ticks between two lines of figures: 10 s.
const REPORT_EVERY: usize = 200;
/// Datagrams that wait for the program. More are lost, as on any network.
const WAITING: usize = 100_000;

struct Options {
    listen: SocketAddr,
    world: String,
    /// That walk the players. The network has one more.
    threads: NonZeroUsize,
    /// Of the snapshot store.
    nats: String,
    /// How many NATS servers keep each record.
    copies: usize,
}

fn options(mut args: impl Iterator<Item = String>) -> Option<Options> {
    let mut options = Options {
        // The states go to whoever asks, so only a gateway on this machine can unless told otherwise.
        listen: SocketAddr::from(([127, 0, 0, 1], 4100)),
        world: "test".to_owned(),
        threads: thread::available_parallelism().unwrap_or(NonZeroUsize::MIN),
        nats: "127.0.0.1:4222".to_owned(),
        copies: 1,
    };
    while let Some(flag) = args.next() {
        let value = args.next()?;
        match flag.as_str() {
            "--listen" => options.listen = value.parse().ok()?,
            "--world" => options.world = value,
            "--threads" => options.threads = value.parse().ok()?,
            "--nats" => options.nats = value,
            "--copies" => options.copies = value.parse().ok()?,
            _ => return None,
        }
    }
    Some(options)
}

/// A UDP socket that is read all the time, also while a tick runs: what the system keeps for a
/// socket is a few hundred datagrams, far less than the players send in one tick.
struct Socket(UdpSocket);

type Arrival = (SocketAddr, Vec<u8>);

impl Socket {
    fn bind(address: SocketAddr) -> io::Result<(Self, Receiver<Arrival>)> {
        let socket = UdpSocket::bind(address)?;
        if let Some(small) = ask_for_room(&socket)? {
            report(&format!("warning: {small}"));
        }
        let reader = socket.try_clone()?;
        let (arrived, arrivals) = sync_channel(WAITING);
        thread::spawn(move || {
            // One byte more, to tell a datagram that is too long from one that just fits.
            let mut buffer = [0; MAX_DATAGRAM + 1];
            loop {
                match reader.recv_from(&mut buffer) {
                    Ok((length, from)) if length <= MAX_DATAGRAM => {
                        arrived.try_send((from, buffer[..length].to_vec())).ok();
                    }
                    // Too long, or an error about an earlier datagram.
                    Ok(_) | Err(_) => {}
                }
            }
        });
        Ok((Self(socket), arrivals))
    }
}

impl Datagrams for Socket {
    fn send(&mut self, to: SocketAddr, payload: &[u8]) {
        // The reader waits on this socket, but a tick must not. A datagram that cannot leave is a lost datagram.
        send_at_once(&self.0, to, payload).ok();
    }

    fn receive(&mut self) -> Option<Arrival> {
        // The arrivals go straight from the reader to the loop.
        None
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "the program is where the real clock is read"
)]
fn run(options: &Options) -> Result<(), Box<dyn std::error::Error>> {
    let body = Body::new(0.4, 1.8, 4.0).ok_or("the body of a player makes no sense")?;
    let loading = Instant::now();
    let world = load_world(&options.world, body)?;
    for line in world.notice.lines().filter(|line| !line.is_empty()) {
        report(line);
    }
    report(&format!(
        "loaded {} in {:.1?}",
        options.world,
        loading.elapsed()
    ));
    let (mut socket, arrivals) = Socket::bind(options.listen)?;

    let start = Instant::now();
    let mut pace = Pace::new(SystemTime::now().duration_since(UNIX_EPOCH)?);
    let simulation = Simulation::new(world, body, pace.tick(Duration::ZERO));
    let store = NatsStore::connect(&[&options.nats], options.copies)?;
    let keeper = Keeper::new(THE_ZONE, name()?, Box::new(store));
    let mut server = Server::kept(simulation.on_threads(options.threads)?, keeper);
    let mut running = false;
    let mut figures = Figures::default();
    report(&format!("listening on {}", options.listen));
    loop {
        let due = start.elapsed() + pace.wait(start.elapsed());
        loop {
            let left = due.saturating_sub(start.elapsed());
            if left.is_zero() {
                break;
            }
            match arrivals.recv_timeout(left) {
                Ok((from, payload)) => server.receive(start.elapsed(), from, &payload),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return Err("the socket is gone".into()),
            }
        }
        // What came in while the last tick ran.
        for (from, payload) in arrivals.try_iter().take(WAITING) {
            server.receive(start.elapsed(), from, &payload);
        }
        let began = start.elapsed();
        server.tick(began, pace.tick(began), &mut socket);
        if server.runs() != running {
            running = !running;
            report(if running {
                "runs the zone"
            } else {
                "stops: it could not reach the store in time, and waits for the zone"
            });
        }
        figures.add(start.elapsed().saturating_sub(began));
        if figures.count() >= REPORT_EVERY
            && let Some(times) = figures.take()
        {
            let entities = server.simulation().walkers().len();
            let turned_away = server.simulation().turned_away();
            report(&format!(
                "{times}, {entities} entities, {turned_away} turned away"
            ));
        }
    }
}

/// Tells this run of the program from any other.
fn name() -> io::Result<u64> {
    let mut bytes = [0; 8];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(u64::from_le_bytes(bytes))
}

#[expect(clippy::print_stderr, reason = "the figures of the program")]
fn report(line: &str) {
    eprintln!("zone server: {line}");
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
