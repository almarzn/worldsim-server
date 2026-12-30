//! Whatever reacts in milliseconds stays in the zone server: positions, sight, shots.

use std::{
    error::Error,
    io,
    net::{SocketAddr, UdpSocket},
    num::NonZeroUsize,
    process::ExitCode,
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, sync_channel},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use worldsim_bus::{Nats, NatsOptions, NatsWorldBus, Reader};
use worldsim_core::{Tick, Vec3, ZoneId};
use worldsim_network::{Datagrams, MAX_DATAGRAM, ask_for_room, send_at_once};
use worldsim_urban_rules::Urban;
use worldsim_world_messages::{Filter, InvalidName, Name, Timestamp};
use worldsim_zone_messages::WorldMap;
use worldsim_zone_server::{
    Body, Cuts, Figures, Link, Pace, Server, Simulation, World, asked_since, load_world, start_in,
};
use worldsim_zones::ZoneLayout;

mod post;

use post::{Held, Layout, owns};

const USAGE: &str = "usage: worldsim-zone-server [--listen ADDRESS] [--world test|FILE] [--threads N] \
                     [--characters N] [--patrol PERCENT] [--traffic N] [--rides N] [--room N] [--nats ADDRESS] [--modules NAME,..] \
                     [--layout WEST,SOUTH,SIDE,COLUMNS,ROWS] [--zones N]
\
                     With --layout, which needs --nats, the server takes a zone that has no server, or waits for one. \
                     SIDE is a multiple of 100 m. --zones is how many zones there are, if some have no ground yet. \
                     Each zone of the layout starts with the --characters.";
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
/// How often a server that has no tick to run yet looks for answers.
const LOOK_EVERY: Duration = Duration::from_millis(10);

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
    /// How many zones, with those that have no ground at first.
    zones: u32,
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
        zones: 0,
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
            "--zones" => options.zones = value.parse().ok()?,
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
    zone: Option<(ZoneId, u32, &Arc<WorldMap>)>,
) -> Result<Simulation, Box<dyn Error + Send + Sync>> {
    let mut nobody = false;
    let mut characters = options.characters;
    if let Some((zone, _, map)) = zone {
        characters = usize::try_from(map.characters(zone)).unwrap_or(usize::MAX);
        let start = start_in(&world.lanes, world.start, &map.cells, zone);
        nobody = start.is_none();
        world.start = start.unwrap_or(world.start);
    }
    // The traffic takes its own: the world keeps them, to park rides beside them.
    let lanes = world.lanes.clone();
    let mut simulation = Simulation::new(world, body, loaded);
    if let Some((_, number, _)) = zone {
        simulation = simulation.numbered(number);
    }
    if options.characters > 0 || options.traffic > 0 || options.rides > 0 {
        let town = Urban::new().map_err(|error| format!("the town makes no sense: {error:?}"))?;
        let town = Box::new(town.patrolled(options.patrol));
        let some = |count| if nobody { 0 } else { count };
        let mine = zone.map(|(zone, _, map)| owns(map, zone));
        let cuts =
            zone.map(|(zone, _, map)| (zone, Cuts::new(&lanes, |place| map.cells.owner(place))));
        let owns = move |place| mine.as_ref().is_none_or(|owns| owns(place));
        simulation = simulation
            .inhabited_where(town, some(characters), owns.clone())
            .with_traffic_in(lanes, some(options.traffic), cuts)
            .with_rides_where(some(options.rides), owns)
            .with_room(options.room);
    }
    Ok(simulation.on_threads(options.threads)?)
}

/// [`populate`], while the lease is renewed: a large crowd takes longer than a lease.
fn populate_and_hold(
    options: &Options,
    world: World,
    body: Body,
    loaded: Tick,
    (held, map): (&mut Option<Held>, Option<&Arc<WorldMap>>),
    clock: impl Fn() -> Duration,
) -> Result<Simulation, Box<dyn Error + Send + Sync>> {
    thread::scope(|scope| {
        let zone = held
            .as_ref()
            .zip(map)
            .map(|(held, map)| (held.zone, held.number, map));
        let making = scope.spawn(move || populate(options, world, body, loaded, zone));
        while let Some(held) = held
            && !making.is_finished()
        {
            held.renew(clock());
            pause();
        }
        making.join().map_err(|_| "the world cannot be filled")?
    })
}

fn link(
    nats: &Nats,
    modules: Vec<Name>,
    started: Timestamp,
    simulation: &Simulation,
) -> Result<Link<NatsWorldBus>, InvalidName> {
    let bus = nats.world(Reader::Since(asked_since(started)), &[Filter::intentions()]);
    Link::new(bus, modules, simulation)
}

/// Takes what comes from the network until it is time for the next tick.
fn receive_until(
    due: Duration,
    arrivals: &Receiver<(SocketAddr, Vec<u8>)>,
    server: &mut Server<Simulation>,
    clock: impl Fn() -> Duration,
) -> Result<(), &'static str> {
    loop {
        let left = due.saturating_sub(clock());
        if left.is_zero() {
            break;
        }
        match arrivals.recv_timeout(left) {
            Ok((from, payload)) => server.receive(clock(), from, &payload),
            Err(RecvTimeoutError::Timeout) => break,
            Err(RecvTimeoutError::Disconnected) => return Err("the socket is gone"),
        }
    }
    // What came in while the last tick ran.
    for (from, payload) in arrivals.try_iter().take(WAITING) {
        server.receive(clock(), from, &payload);
    }
    Ok(())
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
    if let (Some(layout), Some(address)) = (&options.layout, &options.nats) {
        let characters = u32::try_from(options.characters)?;
        let zones = (options.zones, characters);
        let (zone, shared) = Held::wait(layout, zones, address, || start.elapsed())?;
        held = Some(zone);
        // The number of a tick must mean the same in every zone, so all go by the clock of the store.
        epoch = shared;
    }
    let mut pace = Pace::new(epoch);
    let loaded = pace.tick(start.elapsed());
    let ground = match &held {
        Some(held) => Some(held.map(loaded)?),
        None => None,
    };
    let lanes = held.as_ref().map(|_| world.lanes.clone());
    let map = ground.as_ref().map(|(_, map)| map);
    let holding = (&mut held, map);
    let simulation = populate_and_hold(options, world, body, loaded, holding, || start.elapsed())?;
    let mut post = None;
    if let Some(((held, ground), (nats, lanes))) = held.zip(ground).zip(nats.as_ref().zip(lanes)) {
        post = Some(held.open(nats, ground, lanes, door));
    }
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
        receive_until(due, &arrivals, &mut server, || start.elapsed())?;
        let began = start.elapsed();
        if let Some(link) = &mut link {
            let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
            link.before(server.simulation_mut(), clock(now));
        }
        let tick = pace.tick(began);
        if let Some(post) = &mut post
            && !post.before(&mut server, &mut pace, (began, tick))?
        {
            return Err("another server may have the zone by now".into());
        }
        if let (Some(post), Some(link)) = (&mut post, &mut link) {
            for (character, errands) in post.border.take_errands() {
                link.come(character, errands);
            }
        }
        server.tick(began, tick, &mut socket);
        if let Some(link) = &mut link {
            let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
            link.after(server.simulation_mut(), clock(now));
        }
        if let Some(post) = &mut post {
            let errands = |character| {
                let link = link.as_mut();
                link.map_or_default(|link| link.leave(character))
            };
            post.border.after_with(server.simulation_mut(), errands);
        }
        let took = start.elapsed().saturating_sub(began);
        figures.add(took);
        if let Some(post) = &mut post {
            post.worked(server.simulation(), took);
        }
        if figures.count() >= REPORT_EVERY
            && let Some(times) = figures.take()
        {
            report(&format!("{times}, {}", census(server.simulation())));
        }
    }
}

fn census(simulation: &Simulation) -> String {
    let entities = simulation.walkers().len();
    let characters = simulation.characters();
    let rides = simulation.rides();
    let parked = simulation.parked();
    let turned_away = simulation.turned_away();
    format!(
        "{entities} entities, {characters} of them characters, {rides} rides in the traffic and {parked} for players, \
         {turned_away} turned away"
    )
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
