//! What every kernel promises, and the two of them side by side.

#![allow(
    clippy::expect_used,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;

use std::{collections::BTreeMap, net::SocketAddr, time::Duration};

use common::{geometry, walker, world};
use worldsim_core::{EntityId, Shot, ShotNumber, Shots, Tick, Vec3, Wish};
use worldsim_network::{
    ConnectionId, Datagrams, FromZone, Sequence, ToZone, ZoneEntity, ZoneInput,
};
use worldsim_zone_server::{Kernel, OpenGround, Server, Simulation};

const LOADED: Tick = Tick(100);
const SECOND: u64 = 20;
const GATEWAY: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 1);

#[derive(Default)]
struct Sent(Vec<Vec<u8>>);

impl Datagrams for Sent {
    fn send(&mut self, _: SocketAddr, payload: &[u8]) {
        self.0.push(payload.to_vec());
    }

    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        None
    }
}

fn simulation() -> Simulation {
    let geometry = geometry(&[[-80.0, -80.0, 80.0, 80.0]], &[]);
    Simulation::new(world(&geometry, walker()), walker(), LOADED)
}

fn open_ground() -> OpenGround {
    OpenGround::new(walker(), Vec3::default(), LOADED)
}

#[derive(Clone, Copy)]
struct Packet {
    entity: u64,
    connection: u64,
    sequence: u32,
    seen: Tick,
    wish: Wish,
    shot: u32,
}

impl Packet {
    fn new(connection: u64, sequence: u32, seen: Tick) -> Self {
        Self {
            entity: 7,
            connection,
            sequence,
            seen,
            wish: Wish::STAY,
            shot: 0,
        }
    }

    fn encode(self) -> Vec<u8> {
        let shot = Shot {
            number: ShotNumber(self.shot),
            seen: self.seen,
            at: Vec3::new(5.0, 0.0, 1.0),
        };
        let shots = (self.shot != 0).then_some(shot);
        ToZone::Inputs(vec![ZoneInput {
            entity: EntityId(self.entity),
            connection: ConnectionId(self.connection),
            sequence: Sequence(self.sequence),
            seen: self.seen,
            wish: self.wish,
            shots: Shots::new(shots).expect("few shots"),
            board: None,
            motion: None,
        }])
        .encode()
        .remove(0)
    }
}

/// One tick of a server, and what it tells a gateway, in the order of the IDs.
fn tick(server: &mut Server<impl Kernel>, packets: &[Packet]) -> Vec<ZoneEntity> {
    tick_at(server, Tick(0), packets)
}

fn tick_at(server: &mut Server<impl Kernel>, now: Tick, packets: &[Packet]) -> Vec<ZoneEntity> {
    server.receive(Duration::ZERO, GATEWAY, &ToZone::Listen.encode()[0]);
    for packet in packets {
        server.receive(Duration::ZERO, GATEWAY, &packet.encode());
    }
    let mut sent = Sent::default();
    server.tick(Duration::ZERO, now, &mut sent);
    let mut states: Vec<ZoneEntity> = sent
        .0
        .iter()
        .flat_map(|payload| {
            let FromZone::States { states, .. } = FromZone::decode(payload).expect("states");
            states
        })
        .collect();
    states.sort_by_key(|one| one.state.id);
    states
}

fn connection(states: &[ZoneEntity]) -> Option<u64> {
    Some(states.first()?.controlled?.connection.0)
}

fn an_old_connection_never_takes_back(kernel: impl Kernel) {
    let mut server = Server::new(kernel);
    assert_eq!(
        connection(&tick(&mut server, &[Packet::new(1, 9, LOADED)])),
        Some(1)
    );
    assert_eq!(
        connection(&tick(&mut server, &[Packet::new(2, 1, LOADED)])),
        Some(2)
    );
    assert_eq!(
        connection(&tick(&mut server, &[Packet::new(1, 10, LOADED)])),
        Some(2)
    );
}

fn an_input_from_before_the_load_counts_for_nobody(kernel: impl Kernel) {
    let mut server = Server::new(kernel);
    assert_eq!(
        tick(&mut server, &[Packet::new(1, 1, Tick(LOADED.0 - 1))]),
        []
    );
    assert_eq!(tick(&mut server, &[Packet::new(1, 1, LOADED)]).len(), 1);
}

fn who_says_nothing_leaves_and_comes_back_through_any_connection(kernel: impl Kernel) {
    let mut server = Server::new(kernel);
    tick(&mut server, &[Packet::new(5, 1, LOADED)]);
    for _ in 1..10 * SECOND {
        assert_eq!(tick(&mut server, &[]).len(), 1);
    }
    assert_eq!(tick(&mut server, &[]), []);
    let gone = server.simulation().tick();
    for _ in 0..58 * SECOND {
        tick(&mut server, &[]);
    }
    assert_eq!(
        tick(&mut server, &[Packet::new(6, 1, Tick(gone.0 - 1))]),
        []
    );
    assert_eq!(
        connection(&tick(&mut server, &[Packet::new(1, 1, gone)])),
        Some(1)
    );
}

fn the_tick_is_now_unless_that_goes_back(kernel: impl Kernel) {
    let mut server = Server::new(kernel);
    for (now, expected) in [(0, 101), (150, 150), (150, 151), (90, 152), (153, 153)] {
        tick_at(&mut server, Tick(now), &[]);
        assert_eq!(server.simulation().tick(), Tick(expected));
    }
}

#[test]
fn each_kernel_keeps_its_promises() {
    the_tick_is_now_unless_that_goes_back(simulation());
    the_tick_is_now_unless_that_goes_back(open_ground());
    an_old_connection_never_takes_back(simulation());
    an_old_connection_never_takes_back(open_ground());
    an_input_from_before_the_load_counts_for_nobody(simulation());
    an_input_from_before_the_load_counts_for_nobody(open_ground());
    who_says_nothing_leaves_and_comes_back_through_any_connection(simulation());
    who_says_nothing_leaves_and_comes_back_through_any_connection(open_ground());
}

struct Dice(u64);

impl Dice {
    fn below(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }

    /// Of one of four players, from a few connections, now and then late, repeated or out of order.
    fn packet(&mut self, now: Tick) -> Packet {
        let wishes = [(0.0, 0.0), (1.0, 0.0), (0.0, -1.0), (-0.6, 0.8), (0.3, 0.1)];
        let (east, north) = wishes[usize::try_from(self.below(5)).expect("small")];
        let sequence = u32::try_from(now.0 - self.below(4)).expect("small");
        Packet {
            entity: 1 + self.below(4),
            connection: 1 + now.0 / 400 + self.below(3),
            sequence,
            seen: Tick(now.0.saturating_sub(self.below(8) * self.below(40))),
            wish: Wish::new(east, north).expect("finite"),
            shot: if self.below(6) == 0 { sequence } else { 0 },
        }
    }
}

#[test]
fn both_kernels_agree_on_who_is_there_who_controls_it_and_how_it_moves() {
    let close = |one: f32, other: f32| (one - other).abs() < 0.05;
    let (mut left, mut came) = (0, 0);
    for seed in 1..=8 {
        let mut dice = Dice(seed);
        let (mut one, mut other) = (Server::new(simulation()), Server::new(open_ground()));
        let mut before = 0;
        let mut places = BTreeMap::new();
        // Everyone is silent for a while, long enough to leave.
        for number in 0..75 * SECOND {
            let now = one.simulation().tick();
            let quiet = number % (60 * SECOND) > 45 * SECOND;
            let packets: Vec<Packet> = (0..if quiet { 0 } else { dice.below(4) })
                .map(|_| dice.packet(now))
                .collect();
            let (seen, expected) = (tick(&mut one, &packets), tick(&mut other, &packets));
            assert_eq!(seen.len(), expected.len(), "seed {seed}, tick {number}");
            for (a, b) in seen.iter().zip(&expected) {
                let at = format!("seed {seed}, tick {number}: {a:?} and {b:?}");
                assert_eq!(
                    (a.state.id, a.controlled),
                    (b.state.id, b.controlled),
                    "{at}"
                );
                let was = places.insert(a.state.id, (a.state.position, b.state.position));
                if let Some((was_a, was_b)) = was {
                    let (a, b) = (a.state.position, b.state.position);
                    let moved = [a.x - was_a.x, a.y - was_a.y, b.x - was_b.x, b.y - was_b.y];
                    assert!(
                        close(moved[0], moved[2]) && close(moved[1], moved[3]),
                        "{at}"
                    );
                }
                let ([a, b], [c, d]) = (
                    [a.state.velocity, b.state.velocity],
                    [a.state.heading, b.state.heading],
                );
                assert!(close(a.x, b.x) && close(a.y, b.y) && close(c, d), "{at}");
            }
            left += usize::from(seen.len() < before);
            came += usize::from(seen.len() > before);
            before = seen.len();
            places.retain(|&id, _| seen.iter().any(|one| one.state.id == id));
        }
    }
    assert!(left >= 8 && came >= 8, "{left} left, {came} came");
}

#[test]
fn nobody_lives_on_open_ground() {
    let mut kernel = open_ground();
    assert!(kernel.universe().is_none());
    assert!(!kernel.has_character(EntityId(1)));
    assert_eq!(kernel.take_words().len(), 0);
}
