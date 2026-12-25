//! How long one tick takes with many walkers, in a made-up city or in a world file.
//!
//! `cargo run --release -p worldsim-zone-server --example walkers [-- [--ticks N] [--threads N] [--characters] [FILE] [WALKERS..]]`
//!
//! With `--characters` the numbers are of characters, which live around the start: first calm, then all getting away.
//!
//! Two runs with the same options print the same digest of the states, unless walking has changed.

#![expect(
    clippy::print_stdout,
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "a measurement: it reads the real clock, prints, and stops at the first surprise"
)]

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    net::{SocketAddr, UdpSocket},
    num::NonZeroUsize,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use worldsim_core::{
    Ability, Character, EntityId, EntityState, Go, KindId, Order, Sense, Shots, Signs, StanceId,
    Tick, Universe, Vec3, Wish,
};
use worldsim_navigation::{
    Agent, Ball, Collisions, Contact, Geometry, Hit, Lanes, Mesh, Navmesh, NoPath, Paths,
    RapierCollisions, Solid,
};
use worldsim_network::{ConnectionId, Datagrams, Sequence, ToZone};
use worldsim_zone_server::{Body, Figures, Input, Server, Simulation, World, load_world};

/// Half the side of the city, in meters.
const HALF: f32 = 500.0;
/// From one building to the next. Streets are what the building leaves.
const PITCH: f32 = 24.0;
/// Ticks measured, after as many to warm up.
const TICKS: u32 = 600;

fn city() -> Geometry {
    // Ground in squares of 10 m, so that rays go through a tree as deep as on a real map.
    let side: u16 = 100;
    let step = 2.0 * HALF / f32::from(side);
    let row = u32::from(side) + 1;
    let vertices = (0..=side)
        .flat_map(|y| (0..=side).map(move |x| (x, y)))
        .map(|(x, y)| Vec3::new(f32::from(x) * step - HALF, f32::from(y) * step - HALF, 0.0))
        .collect();
    let triangles = (0..u32::from(side))
        .flat_map(|y| (0..u32::from(side)).map(move |x| y * row + x))
        .flat_map(|a| [[a, a + 1, a + row + 1], [a, a + row + 1, a + row]])
        .collect();
    let ground = Mesh::new(vertices, triangles).expect("a ground");

    let mut obstacles = Vec::new();
    let across: u16 = 40;
    for column in 0..across {
        for line in 0..across {
            // Off the grid of the streets, so that the start is in one.
            let x = (f32::from(column) - f32::from(across) / 2.0 + 0.5) * PITCH;
            let y = (f32::from(line) - f32::from(across) / 2.0 + 0.5) * PITCH;
            obstacles.push(building(x, y, 8.0));
        }
    }
    Geometry { ground, obstacles }
}

/// Twelve walls, 16 m or so across.
fn building(x: f32, y: f32, half: f32) -> Solid {
    const SIDES: u16 = 12;
    let count = u32::from(SIDES);
    let ring = |z: f32| {
        (0..SIDES).map(move |i| {
            let angle = f32::from(i) / f32::from(SIDES) * std::f32::consts::TAU;
            let radius = if i % 3 == 0 { half * 1.15 } else { half };
            Vec3::new(x + radius * angle.cos(), y + radius * angle.sin(), z)
        })
    };
    let vertices = ring(0.0).chain(ring(12.0)).collect();
    let mut triangles = Vec::new();
    for i in 0..count {
        let next = (i + 1) % count;
        triangles.push([i, next, count + next]);
        triangles.push([i, count + next, count + i]);
    }
    for i in 1..count - 1 {
        triangles.push([count, count + i, count + i + 1]);
        triangles.push([0, i + 1, i]);
    }
    Solid::new(Mesh::new(vertices, triangles).expect("a mesh")).expect("closed")
}

/// One world for several simulations.
#[derive(Clone)]
struct Shared(Arc<World>);

impl Collisions for Shared {
    fn first_hit(&self, from: Vec3, to: Vec3) -> Option<Hit> {
        self.0.collisions.first_hit(from, to)
    }

    fn contacts(&self, ball: Ball) -> Vec<Contact> {
        self.0.collisions.contacts(ball)
    }

    fn part(&self, low: Vec3, high: Vec3) -> Box<dyn Collisions + '_> {
        self.0.collisions.part(low, high)
    }
}

impl Paths for Shared {
    fn path(&self, from: Vec3, to: Vec3) -> Result<Vec<Vec3>, NoPath> {
        self.0.paths.path(from, to)
    }
}

impl Shared {
    fn world(&self) -> World {
        World {
            notice: String::new(),
            collisions: Box::new(self.clone()),
            paths: Box::new(self.clone()),
            lanes: Lanes::default(),
            start: self.0.start,
        }
    }
}

fn made_up(body: Body) -> World {
    let geometry = city();
    let agent = Agent {
        radius: body.radius(),
        height: body.height(),
        step: 0.4,
        slope: std::f32::consts::FRAC_PI_4,
    };
    World {
        notice: String::new(),
        collisions: Box::new(RapierCollisions::new(&geometry)),
        paths: Box::new(Navmesh::new(&geometry, &agent).expect("paths")),
        lanes: Lanes::default(),
        start: Vec3::default(),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Scene {
    /// Everybody appears around the start, and walks at full speed.
    Crowd,
    /// Walkers are all over the map, and one in three stands still.
    Spread,
}

impl Scene {
    fn wish(self, entity: u32, tick: u32) -> Wish {
        if self == Self::Spread && entity.is_multiple_of(3) {
            Wish::STAY
        } else {
            wander(entity, tick)
        }
    }

    fn input(self, entity: u32, tick: u32) -> Input {
        Input {
            entity: EntityId(entity.into()),
            connection: 1,
            sequence: tick,
            seen: Tick(tick.into()),
            wish: self.wish(entity, tick),
            shots: Shots::NONE,
            board: None,
            motion: None,
        }
    }
}

/// The wish of a walker: a direction that it keeps for about 4 s.
fn wander(entity: u32, tick: u32) -> Wish {
    let turn = (tick + entity * 7) / 80;
    let mixed = entity
        .wrapping_mul(2_654_435_761)
        .wrapping_add(turn.wrapping_mul(40_503));
    let [_, _, high, low] = mixed.wrapping_mul(2_246_822_519).to_be_bytes();
    let angle =
        f32::from(u16::from_be_bytes([high, low])) / f32::from(u16::MAX) * std::f32::consts::TAU;
    Wish::new(angle.cos(), angle.sin()).expect("finite")
}

/// The time all threads of this program have run, which other programs do not stretch. Those that
/// have ended count too. In steps of 10 ms, so only a mean over many ticks says something.
fn running() -> Duration {
    let stat = std::fs::read_to_string("/proc/self/stat").expect("Linux");
    // The name of the program, in parentheses, can hold spaces.
    let (_, fields) = stat.rsplit_once(')').expect("a name");
    let steps: u64 = fields
        .split_whitespace()
        .skip(11)
        .take(2)
        .map(|steps| steps.parse::<u64>().expect("a number"))
        .sum();
    Duration::from_millis(steps * 10)
}

/// Sends over UDP, and notes when the first datagram left.
struct Wire {
    socket: UdpSocket,
    first: Option<Instant>,
    datagrams: u64,
    bytes: u64,
}

impl Datagrams for Wire {
    fn send(&mut self, to: SocketAddr, payload: &[u8]) {
        self.first.get_or_insert_with(Instant::now);
        self.datagrams += 1;
        self.bytes += payload.len() as u64;
        self.socket.send_to(payload, to).expect("sent");
    }

    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        None
    }
}

/// Free places all over a map, not only around its start: nothing of the world is in the cache
/// for the next walker.
fn spots(world: &Shared) -> impl Iterator<Item = Vec3> + '_ {
    let mut random = 1_u32;
    let mut next = move || {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        let [_, _, high, low] = random.to_be_bytes();
        f32::from(u16::from_be_bytes([high, low])) / f32::from(u16::MAX) * 12_000.0 - 6_000.0
    };
    std::iter::repeat_with(move || Vec3::new(next(), next(), 0.0)).filter(|spot| {
        let chest = Vec3::new(spot.x, spot.y, 0.9);
        let free = world.contacts(Ball {
            center: chest,
            radius: 1.0,
        });
        let below = Vec3::new(spot.x, spot.y, -0.4);
        free.is_empty() && world.first_hit(chest, below).is_some()
    })
}

/// The same for the same states, bit for bit.
fn digest(simulation: &Simulation) -> u64 {
    let mut hasher = DefaultHasher::new();
    for walker in simulation.walkers() {
        let state = walker.state;
        let number = walker.controlled.map(|by| (by.connection, by.sequence));
        (state.id, number).hash(&mut hasher);
        for v in [state.position, state.velocity] {
            [v.x, v.y, v.z].map(f32::to_bits).hash(&mut hasher);
        }
        state.heading.to_bits().hash(&mut hasher);
    }
    hasher.finish()
}

fn measure(
    world: &Shared,
    body: Body,
    scene: Scene,
    walkers: u32,
    ticks: u32,
    threads: NonZeroUsize,
) {
    let mut simulation = Simulation::new(world.world(), body, Tick(0))
        .on_threads(threads)
        .expect("threads");
    if scene == Scene::Spread {
        for (entity, position) in (0..walkers).zip(spots(world)) {
            simulation.enter(&scene.input(entity, 0), position);
        }
    }
    let mut server = Server::new(simulation);
    // Nobody reads this socket: the system drops what does not fit.
    let sink = UdpSocket::bind("127.0.0.1:0").expect("a socket");
    let gateway = sink.local_addr().expect("an address");
    let mut wire = Wire {
        socket: UdpSocket::bind("127.0.0.1:0").expect("a socket"),
        first: None,
        datagrams: 0,
        bytes: 0,
    };

    let [mut receive, mut step, mut send, mut tick] = std::array::from_fn(|_| Figures::default());
    // The ticks while the walkers come in, 200 at a time.
    let mut arriving = Figures::default();
    let mut ran = Duration::ZERO;
    for number in 1..=2 * ticks {
        let now = Duration::from_millis(u64::from(number) * 50);
        let packets: Vec<Vec<u8>> = (0..walkers)
            .map(|entity| {
                let input = scene.input(entity, number);
                ToZone::Input {
                    entity: input.entity,
                    connection: ConnectionId(input.connection),
                    sequence: Sequence(input.sequence),
                    seen: input.seen,
                    wish: input.wish,
                    shots: Shots::NONE,
                    board: None,
                    motion: None,
                }
                .encode()
            })
            .collect();
        server.receive(now, gateway, &ToZone::Listen.encode());

        let ran_before = running();
        let began = Instant::now();
        for packet in &packets {
            server.receive(now, SocketAddr::from(([127, 0, 0, 1], 1)), packet);
        }
        let received = began.elapsed();
        wire.first = None;
        server.tick(now, Tick(u64::from(number)), &mut wire);
        let whole = began.elapsed();
        let first = wire.first.expect("states sent").duration_since(began);

        if number <= walkers.div_ceil(200) {
            arriving.add(whole);
        }
        if number > ticks {
            ran += running().saturating_sub(ran_before);
            receive.add(received);
            step.add(first.saturating_sub(received));
            send.add(whole.saturating_sub(first));
            tick.add(whole);
        }
    }

    let simulation = server.simulation();
    let (mut far, mut moving) = (0.0_f32, 0);
    for walker in simulation.walkers() {
        let state = walker.state;
        far = far.max(state.position.x.hypot(state.position.y));
        moving += u32::from(state.velocity.x.hypot(state.velocity.y) > 2.0);
    }
    let all = u64::from(2 * ticks);
    println!(
        "{}: {walkers} walkers asked, {} in the world, {} datagrams and {} KB per tick, \
         farthest {far:.0} m, {moving} at more than half speed, digest {:016x}",
        match scene {
            Scene::Crowd => "crowd",
            Scene::Spread => "spread",
        },
        simulation.walkers().len(),
        wire.datagrams / all,
        wire.bytes / all / 1000,
        digest(simulation)
    );
    println!(
        "  CPU time of a tick, all threads, mean    {:.2} ms",
        ran.as_secs_f64() * 1000.0 / f64::from(ticks)
    );
    for (what, figures) in [
        ("tick (receive + step + encode + send)", &mut tick),
        ("  receive and decode", &mut receive),
        ("  step and encode", &mut step),
        ("  send", &mut send),
        ("while they appear", &mut arriving),
    ] {
        println!("  {what:<40} {}", figures.take().expect("ticks"));
    }
}

/// Characters that wander, until the alarm: then all run from the start, and scream.
#[derive(Clone, Default)]
struct Alarm(Arc<AtomicBool>);

const FLEEING: StanceId = StanceId(1);

impl Universe for Alarm {
    fn player(&self) -> KindId {
        KindId(1)
    }

    fn player_stance(&self, wished: StanceId) -> StanceId {
        wished
    }

    fn ability(&self, _: &EntityState) -> Option<Ability> {
        None
    }

    fn character(&self, _: u64) -> Box<dyn Character> {
        Box::new(self.clone())
    }

    fn signs(&self, state: &EntityState) -> Signs {
        if state.stance == FLEEING {
            Signs {
                seen: 40.0,
                heard: 20.0,
            }
        } else {
            Signs::default()
        }
    }
}

impl Character for Alarm {
    fn kind(&self) -> KindId {
        KindId(2)
    }

    fn notice(&mut self, _: Tick, _: &EntityState, _: &EntityState, _: Sense) {}

    fn think(&mut self, _: Tick, _: &EntityState) -> Order {
        let (go, speed, stance) = if self.0.load(Ordering::Relaxed) {
            (Go::AwayFrom(Vec3::default().into()), 4.0, FLEEING)
        } else {
            (Go::Wander, 1.4, StanceId::default())
        };
        Order {
            go,
            speed,
            stance,
            wary: false,
        }
    }
}

fn measure_characters(
    world: &Shared,
    body: Body,
    characters: usize,
    ticks: u32,
    threads: NonZeroUsize,
) {
    let alarm = Alarm::default();
    let began = Instant::now();
    let mut simulation = Simulation::new(world.world(), body, Tick(0))
        .on_threads(threads)
        .expect("threads")
        .inhabited(Box::new(alarm.clone()), characters);
    println!(
        "{characters} characters asked, {} in the world, placed in {:.1?}",
        simulation.characters(),
        began.elapsed()
    );
    for (phase, fleeing) in [("calm", false), ("all fleeing", true)] {
        // The calm crowd is measured once all have a way. The flight, from its first tick.
        if !fleeing {
            for _ in 0..ticks {
                simulation.step(Tick(0), &[]);
            }
        }
        alarm.0.store(fleeing, Ordering::Relaxed);
        let mut figures = Figures::default();
        let ran_before = running();
        for _ in 0..ticks {
            let began = Instant::now();
            simulation.step(Tick(0), &[]);
            figures.add(began.elapsed());
        }
        let ran = running().saturating_sub(ran_before);
        let moving = simulation
            .walkers()
            .filter(|walker| walker.state.velocity.x.hypot(walker.state.velocity.y) > 1.0)
            .count();
        println!(
            "  {phase:<12} {}, CPU {:.2} ms per tick, {moving} moving at the end, digest {:016x}",
            figures.take().expect("ticks"),
            ran.as_secs_f64() * 1000.0 / f64::from(ticks),
            digest(&simulation)
        );
    }
}

fn main() {
    let body = Body::new(0.4, 1.8, 4.0).expect("a body");
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    let mut option = |name: &str| {
        let given = arguments.first().is_some_and(|first| first == name);
        given.then(|| {
            arguments.remove(0);
            arguments.remove(0)
        })
    };
    let ticks = option("--ticks").map_or(TICKS, |ticks| ticks.parse().expect("a number of ticks"));
    let threads = option("--threads").map_or(NonZeroUsize::MIN, |threads| {
        threads.parse().expect("a number of threads")
    });
    let characters = arguments
        .first()
        .is_some_and(|first| first == "--characters");
    if characters {
        arguments.remove(0);
    }
    let file = arguments
        .first()
        .is_some_and(|first| first.parse::<u32>().is_err())
        .then(|| arguments.remove(0));
    let sizes: Vec<u32> = arguments.iter().filter_map(|n| n.parse().ok()).collect();
    let sizes = if sizes.is_empty() {
        vec![1_000, 5_000, 10_000]
    } else {
        sizes
    };
    let began = Instant::now();
    let world = match &file {
        Some(file) => load_world(file, body).expect("the world"),
        None => made_up(body),
    };
    let world = Shared(Arc::new(world));
    println!(
        "{} ready in {:.1?}, {threads} thread(s), load average {}",
        file.as_deref().unwrap_or("the made-up city"),
        began.elapsed(),
        std::fs::read_to_string("/proc/loadavg")
            .expect("Linux")
            .trim()
    );
    for &walkers in &sizes {
        if characters {
            measure_characters(&world, body, walkers as usize, ticks, threads);
            continue;
        }
        measure(&world, body, Scene::Crowd, walkers, ticks, threads);
        if file.is_some() {
            measure(&world, body, Scene::Spread, walkers, ticks, threads);
        }
    }
}
