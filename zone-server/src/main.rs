//! Whatever reacts in milliseconds stays in the zone server: positions, sight, shots.

use std::{
    error::Error,
    io,
    net::{SocketAddr, UdpSocket},
    num::{NonZeroU16, NonZeroUsize},
    process::ExitCode,
    sync::mpsc::{Receiver, RecvTimeoutError, sync_channel},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use worldsim_bus::{Nats, NatsOptions, NatsWorldBus, NatsZoneBus, Place, Reader};
use worldsim_core::{Tick, Vec3, ZoneId};
use worldsim_network::{Datagrams, MAX_DATAGRAM, ask_for_room, send_at_once};
use worldsim_snapshots::{Lease, NatsStore, NatsStoreOptions, Store};
use worldsim_urban_rules::Urban;
use worldsim_world_messages::{Filter, InvalidName, Name, Timestamp};
use worldsim_zone_server::{
    Body, Border, Figures, Link, Pace, Server, Simulation, World, load_world,
};
use worldsim_zones::FixedGrid;

const USAGE: &str = "usage: worldsim-zone-server [--listen ADDRESS] [--world test|FILE] [--threads N] \
                     [--characters N] [--patrol PERCENT] [--traffic N] [--rides N] [--room N] [--nats ADDRESS] [--modules NAME,..] \
                     [--layout WEST,SOUTH,SIDE,COLUMNS,ROWS]
\
                     With --layout, which needs --nats, the server takes a zone that has no server, or waits for one.";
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
const STORE: NatsStoreOptions = NatsStoreOptions {
    copies: 1,
    retry_after: Duration::from_millis(500),
};
/// How often a server that has no tick to run yet looks for answers.
const LOOK_EVERY: Duration = Duration::from_millis(10);

/// The zones of the world, in a grid.
#[derive(Clone)]
struct Layout {
    grid: FixedGrid,
    zones: Vec<ZoneId>,
}

impl Layout {
    fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split(',').collect();
        let &[west, south, side, columns, rows] = parts.as_slice() else {
            return None;
        };
        let (columns, rows): (NonZeroU16, NonZeroU16) = (columns.parse().ok()?, rows.parse().ok()?);
        let grid = FixedGrid::new(
            west.parse().ok()?,
            south.parse().ok()?,
            side.parse().ok()?,
            columns,
            rows,
        );
        let count = u32::from(columns.get()) * u32::from(rows.get());
        Some(Self {
            grid: grid.ok()?,
            zones: (0..count).map(ZoneId).collect(),
        })
    }
}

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
    /// Without it, there is one zone, and nothing is saved.
    layout: Option<Layout>,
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
        layout: None,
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
            "--layout" => options.layout = Some(Layout::parse(&value)?),
            _ => return None,
        }
    }
    (options.layout.is_none() || options.nats.is_some()).then_some(options)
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

/// The zone that this server has, among several.
struct Post {
    lease: Lease,
    border: Border<NatsZoneBus, NatsStore>,
}

/// Hears what the store says of the lease, and asks for what is due. Only before there is a border: that one takes the
/// answers about players. Gives how far the clock of the store is into the Unix epoch at `now`, if it says so.
fn renew(lease: &mut Lease, store: &mut impl Store, now: Duration) -> Option<Duration> {
    let mut time = None;
    while let Some(answer) = store.answer() {
        time = lease.hear(now, &answer).map(|(time, _)| time).or(time);
    }
    if let Some(question) = lease.question(now) {
        store.ask(question);
    }
    time
}

/// Waits until a zone has no server. Gives how far the clock of the store was into the Unix epoch when `clock` was 0.
fn wait_for_a_zone(
    lease: &mut Lease,
    store: &mut impl Store,
    clock: impl Fn() -> Duration,
) -> (ZoneId, Duration) {
    loop {
        let now = clock();
        if let Some(time) = renew(lease, store, now)
            && let Some(zone) = lease.zone(now)
        {
            return (zone, time.saturating_sub(now));
        }
        pause();
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "the program has nothing else to do before its first tick"
)]
fn pause() {
    thread::sleep(LOOK_EVERY);
}

/// Everything in the world at the first tick.
fn populate(
    options: &Options,
    mut world: World,
    body: Body,
    loaded: Tick,
    zone: Option<(ZoneId, &Layout)>,
) -> Result<Simulation, Box<dyn Error + Send + Sync>> {
    let mut nobody = false;
    if let Some((zone, layout)) = zone {
        let start = world.start_in(&layout.grid, zone);
        nobody = start.is_none();
        world.start = start.unwrap_or(world.start);
    }
    // The traffic takes its own: the world keeps them, to park rides beside them.
    let lanes = world.lanes.clone();
    let mut simulation = Simulation::new(world, body, loaded);
    if let Some((zone, _)) = zone {
        simulation = simulation.numbered_for(zone);
    }
    if options.characters > 0 || options.traffic > 0 || options.rides > 0 {
        let town = Urban::new().map_err(|error| format!("the town makes no sense: {error:?}"))?;
        let town = Box::new(town.patrolled(options.patrol));
        let some = |count| if nobody { 0 } else { count };
        simulation = simulation
            .inhabited(town, some(options.characters))
            .with_traffic(lanes, some(options.traffic))
            .with_rides(some(options.rides))
            .with_room(options.room);
    }
    Ok(simulation.on_threads(options.threads)?)
}

/// Waits for the NATS server: at start-up only.
fn link(
    nats: &Nats,
    modules: Vec<Name>,
    started: Timestamp,
    simulation: &Simulation,
) -> Result<Link<NatsWorldBus>, InvalidName> {
    // What was asked before was asked of other people: characters are not saved yet.
    let bus = nats.world(Reader::Since(started), &[Filter::intentions()]);
    Link::new(bus, modules, simulation)
}

#[expect(
    clippy::disallowed_methods,
    reason = "the program is where the real clock is read"
)]
fn run(options: &Options) -> Result<(), Box<dyn Error + Send + Sync>> {
    let body = Body::new(0.4, 1.8, 4.0).ok_or("the body of a player makes no sense")?;
    let start = Instant::now();
    let world = load_world(&options.world, body)?;
    for line in world.notice.lines().filter(|line| !line.is_empty()) {
        report(line);
    }
    report(&format!(
        "loaded {} in {:.1?}",
        options.world,
        start.elapsed()
    ));
    let (mut socket, arrivals) = Socket::bind(options.listen)?;
    let nats = match &options.nats {
        Some(address) => Some(Nats::connect(&[address], BUS)?),
        None => None,
    };

    let mut epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .saturating_sub(start.elapsed());
    let door: Vec3 = world.start;
    let mut held = None;
    if let (Some(layout), Some(address), Some(nats)) = (&options.layout, &options.nats, &nats) {
        let mut store = NatsStore::connect(&[address], STORE)?;
        let mut lease = Lease::new(layout.zones.clone());
        report("waits for a zone without a server");
        // The number of a tick must mean the same in every zone, so all go by the clock of the store.
        let (zone, shared) = wait_for_a_zone(&mut lease, &mut store, || start.elapsed());
        epoch = shared;
        report(&format!("has zone {}", zone.0));
        held = Some((nats, layout, zone, lease, store));
    }
    let mut pace = Pace::new(epoch);
    let simulation = thread::scope(|scope| {
        let zone = held.as_ref().map(|&(_, layout, zone, ..)| (zone, layout));
        let loaded = pace.tick(start.elapsed());
        let making = scope.spawn(move || populate(options, world, body, loaded, zone));
        // A large crowd takes longer than a lease.
        while let Some((.., lease, store)) = &mut held
            && !making.is_finished()
        {
            renew(lease, store, start.elapsed());
            pause();
        }
        making.join().map_err(|_| "the world cannot be filled")?
    })?;
    let mut post = held.map(|(nats, layout, zone, lease, store)| {
        let bus = nats.zone(Place::Zone(zone));
        let border = Border::new(zone, Box::new(layout.grid.clone()), door, bus, store);
        Post { lease, border }
    });
    let mut server = Server::new(simulation);
    let mut link = match &nats {
        Some(nats) => Some(link(
            nats,
            options.modules.clone(),
            clock(SystemTime::now().duration_since(UNIX_EPOCH)?),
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
        let tick = pace.tick(began);
        if let Some(post) = &mut post {
            let (simulation, inputs) = server.parts_mut();
            let answers = post.border.before(simulation, tick, inputs);
            for answer in &answers {
                if let Some((time, wrong)) = post.lease.hear(began, answer) {
                    pace.follow(began, time, wrong);
                }
            }
            if let Some(question) = post.lease.question(began) {
                post.border.store().ask(question);
            }
            if post.lease.zone(start.elapsed()).is_none() {
                return Err("another server may have the zone by now".into());
            }
        }
        server.tick(began, tick, &mut socket);
        if let Some(link) = &mut link {
            let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
            link.after(server.simulation_mut(), clock(now));
        }
        if let Some(post) = &mut post {
            post.border.after(server.simulation_mut());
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
