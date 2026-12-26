//! Whatever reacts in milliseconds stays in the zone server: positions, sight, shots.

use std::{
    io,
    net::{SocketAddr, UdpSocket},
    num::NonZeroUsize,
    process::ExitCode,
    sync::mpsc::{Receiver, RecvTimeoutError, sync_channel},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use worldsim_bus::{Nats, NatsOptions, NatsWorldBus, Reader};
use worldsim_network::{Datagrams, MAX_DATAGRAM, ask_for_room, send_at_once};
use worldsim_urban_rules::Urban;
use worldsim_world_messages::{Filter, Name, Timestamp};
use worldsim_zone_server::{Body, Figures, Link, Pace, Server, Simulation, load_world};

const USAGE: &str = "usage: worldsim-zone-server [--listen ADDRESS] [--world test|FILE] [--threads N] \
                     [--characters N] [--patrol PERCENT] [--traffic N] [--rides N] [--room N] [--nats ADDRESS] [--modules NAME,..]";
/// Ticks between two lines of figures: 10 s.
const REPORT_EVERY: usize = 200;
/// Datagrams that wait for the program. More are lost, as on any network.
const WAITING: usize = 100_000;
/// Those of production, except for the copies: there is one NATS server.
const BUS: NatsOptions = NatsOptions {
    copies: 1,
    keep_for: Duration::from_mins(15),
    retry_after: Duration::from_millis(500),
    answer_within: Duration::from_secs(5),
};

struct Options {
    listen: SocketAddr,
    world: String,
    /// That walk the players. The network has one more.
    threads: NonZeroUsize,
    /// That live in the town.
    characters: usize,
    /// How many of them, out of 100, patrol the town.
    patrol: u8,
    /// Without it, the characters and the slow modules never hear of each other.
    nats: Option<String>,
    /// The modules that may ask something of a character, highest rank first.
    modules: Vec<Name>,
    /// Rides that drive themselves.
    traffic: usize,
    /// Rides that stand for players to drive. With neither rides nor characters, there is no universe either.
    rides: usize,
    /// The most entities in a square of 150 m before characters make way for players.
    room: usize,
}

fn options(mut args: impl Iterator<Item = String>) -> Option<Options> {
    let mut options = Options {
        // The states go to whoever asks, so only a gateway on this machine can unless told otherwise.
        listen: SocketAddr::from(([127, 0, 0, 1], 4100)),
        world: "test".to_owned(),
        threads: thread::available_parallelism().unwrap_or(NonZeroUsize::MIN),
        characters: 0,
        patrol: 0,
        nats: None,
        modules: vec![Name::new("police").ok()?],
        traffic: 0,
        rides: 0,
        room: 150,
    };
    while let Some(flag) = args.next() {
        let value = args.next()?;
        match flag.as_str() {
            "--listen" => options.listen = value.parse().ok()?,
            "--world" => options.world = value,
            "--threads" => options.threads = value.parse().ok()?,
            "--characters" => options.characters = value.parse().ok()?,
            "--patrol" => {
                options.patrol = value.parse().ok().filter(|&percent| percent <= 100)?;
            }
            "--nats" => options.nats = Some(value),
            "--modules" => {
                options.modules = value
                    .split(',')
                    .map(|module| Name::new(module).ok())
                    .collect::<Option<_>>()?;
            }
            "--traffic" => options.traffic = value.parse().ok()?,
            "--rides" => options.rides = value.parse().ok()?,
            "--room" => options.room = value.parse().ok()?,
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

fn clock(since_epoch: Duration) -> Timestamp {
    Timestamp(u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX))
}

/// Waits for the NATS server: at start-up only.
fn link(
    address: &str,
    modules: Vec<Name>,
    started: Timestamp,
    simulation: &Simulation,
) -> Result<Link<NatsWorldBus>, Box<dyn std::error::Error>> {
    // What was asked before was asked of other people: characters are not saved yet.
    let bus =
        Nats::connect(&[address], BUS)?.world(Reader::Since(started), &[Filter::intentions()]);
    Ok(Link::new(bus, modules, simulation)?)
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

    // The traffic takes its own: the world keeps them, to park rides beside them.
    let lanes = world.lanes.clone();
    let start = Instant::now();
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let mut pace = Pace::new(since_epoch);
    let mut simulation = Simulation::new(world, body, pace.tick(Duration::ZERO));
    if options.characters > 0 || options.traffic > 0 || options.rides > 0 {
        let town = Urban::new().map_err(|error| format!("the town makes no sense: {error:?}"))?;
        let town = Box::new(town.patrolled(options.patrol));
        simulation = simulation
            .inhabited(town, options.characters)
            .with_traffic(lanes, options.traffic)
            .with_rides(options.rides)
            .with_room(options.room);
    }
    let mut server = Server::new(simulation.on_threads(options.threads)?);
    let mut link = match &options.nats {
        Some(address) => Some(link(
            address,
            options.modules.clone(),
            clock(since_epoch),
            server.simulation(),
        )?),
        None => None,
    };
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
        if let Some(link) = &mut link {
            let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
            link.before(server.simulation_mut(), clock(now));
        }
        server.tick(began, pace.tick(began), &mut socket);
        if let Some(link) = &mut link {
            let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
            link.after(server.simulation_mut(), clock(now));
        }
        figures.add(start.elapsed().saturating_sub(began));
        if figures.count() >= REPORT_EVERY
            && let Some(times) = figures.take()
        {
            let entities = server.simulation().walkers().len();
            let characters = server.simulation().characters();
            let rides = server.simulation().rides();
            let parked = server.simulation().parked();
            let turned_away = server.simulation().turned_away();
            report(&format!(
                "{times}, {entities} entities, {characters} of them characters, {rides} rides \
                 in the traffic and {parked} for players, {turned_away} turned away"
            ));
        }
    }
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
