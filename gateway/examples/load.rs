//! What one gateway costs.
//!
//! `cargo run --release -p worldsim-gateway --example load [players] [threads]` times the rounds, with and without real
//! sends.
//! `... --example load burst` says how much of a burst of states gets through a real socket.
#![expect(
    clippy::disallowed_methods,
    clippy::print_stdout,
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    reason = "a measuring program"
)]

use std::{
    env,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};

use worldsim_core::{
    EntityId, EntityState, Health, KindId, Lean, Shots, StanceId, Tick, Vec3, Wish,
};
use worldsim_gateway::{Config, Gateway};
use worldsim_network::{
    Datagrams, FromClient, FromZone, Sequence, Session, ToClient, Udp, VERSION, ZoneEntity,
};

const TICK: Duration = Duration::from_millis(50);
const TICKS: u64 = 200;

/// The time that all threads have run, which other programs on the machine do not add to. In steps of 10 ms, so it only
/// says something over many rounds.
fn processor() -> Duration {
    let figures = std::fs::read_to_string("/proc/self/stat").unwrap();
    // The name of the program, in parentheses, can hold spaces. In user mode and in the kernel: fields 14 and 15.
    let after_name = figures.rsplit(')').next().unwrap();
    let ticks: u64 = after_name
        .split_whitespace()
        .skip(11)
        .take(2)
        .map(|field| field.parse::<u64>().unwrap())
        .sum();
    Duration::from_millis(ticks * 10)
}

fn main() {
    if env::args().nth(1).as_deref() == Some("burst") {
        burst();
        return;
    }
    let mut arguments = env::args().skip(1).map(|one| one.parse().ok());
    let only: Option<u32> = arguments.next().flatten();
    let threads = arguments.next().flatten().unwrap_or(1);
    println!("{threads} threads");
    println!(
        "players, layout, send: round ms (median, 99%, mean on all processors), zone ms, input ms; per player: \
         B/s with headers, datagrams/round, entities/round"
    );
    for players in [1000, 5000]
        .into_iter()
        .filter(|&n| only.is_none_or(|only| n == only))
    {
        for (layout, side) in [("spread over 5 km", 5000.0), ("within 100 m", 70.0)] {
            for real in [false, true] {
                measure(players, threads as usize, layout, side, real);
            }
        }
    }
}

/// What was sent, by all threads.
#[derive(Default)]
struct Sent {
    bytes: AtomicU64,
    datagrams: AtomicU64,
    entities: AtomicU64,
    /// Decoding costs time, so entities are only counted in some rounds, which are not timed.
    count_entities: AtomicBool,
}

#[derive(Default)]
struct Sink {
    sent: Arc<Sent>,
    /// Sends everything through it to `receivers`, to measure what the sends cost.
    real: Option<Box<dyn Datagrams + Send>>,
    receivers: Arc<[SocketAddr]>,
    last: Vec<u8>,
}

impl Datagrams for Sink {
    fn send(&mut self, to: SocketAddr, payload: &[u8]) {
        let sent = &self.sent;
        sent.bytes.fetch_add(payload.len() as u64 + 28, Relaxed);
        sent.datagrams.fetch_add(1, Relaxed);
        if sent.count_entities.load(Relaxed)
            && let Ok(ToClient::State { entities, .. }) = ToClient::decode(payload)
        {
            sent.entities.fetch_add(entities.len() as u64, Relaxed);
        }
        if let Some(socket) = &mut self.real {
            let SocketAddr::V4(to) = to else {
                unreachable!("{to}")
            };
            let receiver = to.ip().to_bits() as usize % self.receivers.len();
            socket.send(self.receivers[receiver], payload);
        }
        self.last.clear();
        self.last.extend_from_slice(payload);
    }

    fn for_another_thread(&self) -> Option<Box<dyn Datagrams + Send>> {
        let real = match &self.real {
            Some(socket) => Some(socket.for_another_thread()?),
            None => None,
        };
        Some(Box::new(Self {
            sent: Arc::clone(&self.sent),
            real,
            receivers: Arc::clone(&self.receivers),
            last: Vec::new(),
        }))
    }

    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        None
    }
}

fn numbers(mut state: u64) -> impl FnMut() -> u64 {
    move || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mixed = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed ^ (mixed >> 31)
    }
}

fn address(n: u32) -> SocketAddr {
    let [_, a, b, c] = n.to_be_bytes();
    SocketAddr::from(([10, a, b, c], 4000))
}

/// Entities in a square, all walking.
fn world(count: u32, side: f32) -> Vec<ZoneEntity> {
    let mut random = numbers(1);
    let mut along = move || (random() % 1_000_000) as f32 / 1_000_000.0;
    (0..count)
        .map(|n| ZoneEntity {
            state: EntityState {
                id: EntityId(u64::from(n) + 1),
                kind: KindId::default(),
                stance: StanceId::default(),
                health: Health::FULL,
                position: Vec3::new(along() * side, along() * side, 30.0),
                velocity: Vec3::new(1.2, -0.7, 0.0),
                heading: 2.0,
                lean: Lean::default(),
                aboard: None,
            },
            controlled: None,
        })
        .collect()
}

fn connect<R: FnMut() -> u64>(
    gateway: &mut Gateway<R>,
    count: u32,
    now: Duration,
    players: &mut Sink,
    zone: &mut Sink,
) -> Vec<Session> {
    let mut sessions: Vec<Session> = Vec::new();
    for n in 0..count {
        let mut cookie = None;
        for _ in 0..2 {
            let hello = FromClient::Hello {
                version: VERSION,
                nonce: 1,
                entity: EntityId(u64::from(n) + 1),
                cookie,
            };
            gateway.from_player(now, address(n), &hello.encode(), players, zone);
            match ToClient::decode(&players.last).unwrap() {
                ToClient::Challenge { cookie: given, .. } => cookie = Some(given),
                ToClient::Welcome { session, .. } => sessions.push(session),
                other @ (ToClient::Refused { .. }
                | ToClient::State { .. }
                | ToClient::Alive
                | ToClient::Gone { .. }
                | ToClient::Replaced { .. }) => unreachable!("{other:?}"),
            }
        }
    }

    sessions
}

fn measure(count: u32, threads: usize, layout: &str, side: f32, real: bool) {
    let zone_address = address(0x00ff_0000);
    let mut gateway = Gateway::new(
        Config {
            zones: vec![zone_address],
            most_players: count as usize,
            threads,
        },
        numbers(2),
    );
    // Nobody reads them, so they are soon full. One for all would make the threads wait for each other.
    let receivers: Vec<Udp> = (0..64)
        .map(|_| Udp::bind("127.0.0.1:0".parse().unwrap()).unwrap())
        .collect();
    let mut players = Sink::default();
    if real {
        let socket = Udp::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        players.real = Some(Box::new(socket));
        players.receivers = receivers.iter().map(|one| one.address().unwrap()).collect();
    }
    let mut zone = Sink::default();
    let mut now = Duration::from_secs(1_700_000_000);

    let sessions = connect(&mut gateway, count, now, &mut players, &mut zone);

    let mut entities = world(count, side);
    let (mut rounds, mut states_in, mut inputs) = (Vec::new(), Vec::new(), Vec::new());
    let mut ran = Duration::ZERO;
    let sent = Arc::clone(&players.sent);
    sent.bytes.store(0, Relaxed);
    sent.datagrams.store(0, Relaxed);
    let mut counted_rounds = 0_u64;
    for tick in 0..TICKS {
        now += TICK;
        for entity in &mut entities {
            entity.state.position.x += 0.06;
        }
        let datagrams = FromZone::States {
            tick: Tick(tick + 1),
            states: entities.clone(),
        }
        .encode();
        let arrive: Vec<Vec<u8>> = (0..count as usize)
            .map(|n| {
                FromClient::Input {
                    session: sessions[n],
                    sequence: Sequence(u32::try_from(tick).unwrap() + 1),
                    seen: Tick(tick),
                    wish: Wish::STAY,
                    shots: Shots::NONE,
                    board: None,
                    motion: None,
                }
                .encode()
            })
            .collect();

        let before = Instant::now();
        for (n, input) in (0..count).zip(&arrive) {
            gateway.from_player(now, address(n), input, &mut players, &mut zone);
        }
        inputs.push(before.elapsed());
        let before = Instant::now();
        for datagram in &datagrams {
            gateway.from_zone(now, zone_address, datagram);
        }
        states_in.push(before.elapsed());

        let count_entities = tick % 20 == 0;
        sent.count_entities.store(count_entities, Relaxed);
        let (before, ran_before) = (Instant::now(), processor());
        gateway.update(now + Duration::from_millis(6), &mut players, &mut zone);
        if count_entities {
            counted_rounds += 1;
        } else {
            rounds.push(before.elapsed());
            ran += processor().saturating_sub(ran_before);
        }
    }

    let median = |times: &mut Vec<Duration>| {
        times.sort_unstable();
        (times[times.len() / 2], times[times.len() * 99 / 100])
    };
    let seconds = (TICK * u32::try_from(TICKS).unwrap()).as_secs_f64();
    let per_player = f64::from(count);
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    let (round, slow) = median(&mut rounds);
    println!(
        "{count}, {layout}, {}: round {:.1} {:.1} {:.1}, zone {:.1}, input {:.1}; {:.0} B/s, {:.1}, {:.0}",
        if real { "UDP" } else { "memory" },
        ms(round),
        ms(slow),
        ms(ran) / rounds.len() as f64,
        ms(median(&mut states_in).0),
        ms(median(&mut inputs).0),
        sent.bytes.load(Relaxed) as f64 / seconds / per_player,
        sent.datagrams.load(Relaxed) as f64 / TICKS as f64 / per_player,
        sent.entities.load(Relaxed) as f64 / counted_rounds as f64 / per_player,
    );
}

/// The states of 10,000 entities sent at once to a socket, read after a pause, as by a gateway that is busy.
fn burst() {
    let datagrams = FromZone::States {
        tick: Tick(1_000_000_000),
        states: world(10_000, 5000.0),
    }
    .encode();
    let sizes: usize = datagrams.iter().map(Vec::len).sum();
    println!("a burst is {} datagrams, {sizes} bytes", datagrams.len());
    let input = FromClient::Input {
        session: Session(u64::MAX),
        sequence: Sequence(1000),
        seen: Tick(1_000_000_000),
        wish: Wish::STAY,
        shots: Shots::NONE,
        board: None,
        motion: None,
    }
    .encode();
    for (what, payloads) in [("states", datagrams), ("inputs", vec![input; 2000])] {
        for busy_ms in [None, Some(0_u64), Some(2), Some(5), Some(20), Some(50)] {
            let mut receiver = Udp::bind("127.0.0.1:0".parse().unwrap()).unwrap();
            let to = receiver.address().unwrap();
            let payloads = &payloads;
            let got = thread::scope(|scope| {
                let sender = scope.spawn(move || {
                    let mut sender = Udp::bind("127.0.0.1:0".parse().unwrap()).unwrap();
                    for payload in payloads {
                        sender.send(to, payload);
                    }
                });
                // `None` reads while the sender sends, as an idle gateway on another core does.
                if let Some(ms) = busy_ms {
                    sender.join().unwrap();
                    thread::sleep(Duration::from_millis(ms));
                }
                let mut got = 0;
                let mut quiet = Instant::now();
                while quiet.elapsed() < Duration::from_millis(100) {
                    if receiver.receive().is_some() {
                        got += 1;
                        quiet = Instant::now();
                    }
                }
                got
            });
            let when = busy_ms.map_or_else(
                || "reading at once".to_owned(),
                |ms| format!("reading {ms} ms after the last send"),
            );
            println!("{what}, {when}: {got} of {} got through", payloads.len());
        }
    }
}
