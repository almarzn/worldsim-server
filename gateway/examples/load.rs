//! What one gateway costs.
//!
//! `cargo run --release -p worldsim-gateway --example load` times the rounds, with and without real sends.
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
    thread,
    time::{Duration, Instant},
};

use worldsim_core::{EntityId, EntityState, Tick, Vec3, Wish};
use worldsim_gateway::{Config, Gateway};
use worldsim_network::{
    Datagrams, FromClient, FromZone, Sequence, Session, ToClient, Udp, VERSION, ZoneEntity,
};

const TICK: Duration = Duration::from_millis(50);
const TICKS: u64 = 200;

/// The time that this thread has run, which other programs on the machine do not add to.
fn processor() -> Duration {
    let figures = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap_or_default();
    let ran = figures.split(' ').next().and_then(|ran| ran.parse().ok());
    Duration::from_nanos(ran.unwrap_or(0))
}

fn main() {
    if env::args().nth(1).as_deref() == Some("burst") {
        burst();
        return;
    }
    println!(
        "players, layout, send: round ms (median, 99%, median on the processor), zone ms, input ms; per player: \
         B/s with headers, datagrams/round, entities/round"
    );
    let only: Option<u32> = env::args().nth(1).and_then(|count| count.parse().ok());
    for players in [1000, 5000]
        .into_iter()
        .filter(|&n| only.is_none_or(|only| n == only))
    {
        for (layout, side) in [("spread over 5 km", 5000.0), ("within 100 m", 70.0)] {
            for real in [false, true] {
                measure(players, layout, side, real);
            }
        }
    }
}

#[derive(Default)]
struct Sink {
    bytes: u64,
    datagrams: u64,
    entities: u64,
    /// Decoding costs time, so entities are only counted in some rounds, which are not timed.
    count_entities: bool,
    /// Sends everything there through a real socket, to measure what the sends cost.
    real: Option<(Udp, SocketAddr)>,
    last: Vec<u8>,
}

impl Datagrams for Sink {
    fn send(&mut self, _: SocketAddr, payload: &[u8]) {
        self.bytes += payload.len() as u64 + 28;
        self.datagrams += 1;
        if self.count_entities
            && let Ok(ToClient::State { entities, .. }) = ToClient::decode(payload)
        {
            self.entities += entities.len() as u64;
        }
        if let Some((socket, to)) = &mut self.real {
            socket.send(*to, payload);
        }
        self.last.clear();
        self.last.extend_from_slice(payload);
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
                position: Vec3::new(along() * side, along() * side, 30.0),
                velocity: Vec3::new(1.2, -0.7, 0.0),
                heading: 2.0,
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

fn measure(count: u32, layout: &str, side: f32, real: bool) {
    let zone_address = address(0x00ff_0000);
    let mut gateway = Gateway::new(
        Config {
            zone: zone_address,
            most_players: count as usize,
        },
        numbers(2),
    );
    let drain = Udp::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let mut players = Sink::default();
    if real {
        let socket = Udp::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        players.real = Some((socket, drain.address().unwrap()));
    }
    let mut zone = Sink::default();
    let mut now = Duration::from_secs(1_700_000_000);

    let sessions = connect(&mut gateway, count, now, &mut players, &mut zone);

    let mut entities = world(count, side);
    let (mut rounds, mut states_in, mut inputs) = (Vec::new(), Vec::new(), Vec::new());
    let mut ran = Vec::new();
    players.bytes = 0;
    players.datagrams = 0;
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
            gateway.from_zone(now, datagram);
        }
        states_in.push(before.elapsed());

        players.count_entities = tick % 20 == 0;
        let (before, ran_before) = (Instant::now(), processor());
        gateway.update(now + Duration::from_millis(6), &mut players, &mut zone);
        if players.count_entities {
            counted_rounds += 1;
        } else {
            rounds.push(before.elapsed());
            ran.push(processor().saturating_sub(ran_before));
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
        ms(median(&mut ran).0),
        ms(median(&mut states_in).0),
        ms(median(&mut inputs).0),
        players.bytes as f64 / seconds / per_player,
        players.datagrams as f64 / TICKS as f64 / per_player,
        players.entities as f64 / counted_rounds as f64 / per_player,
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
