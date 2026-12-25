//! What the zone server answers to gateways.

#![allow(
    clippy::expect_used,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;

use std::{net::SocketAddr, time::Duration};

use common::{geometry, walker, world};
use worldsim_core::{EntityId, ShotNumber, Shots, Tick, Wish};
use worldsim_network::{
    ConnectionId, Controlled, Datagrams, FromZone, Sequence, ToZone, ZoneEntity,
};
use worldsim_zone_server::{Figures, Server, Simulation};

#[derive(Default)]
struct Sent(Vec<(SocketAddr, Vec<u8>)>);

impl Datagrams for Sent {
    fn send(&mut self, to: SocketAddr, payload: &[u8]) {
        self.0.push((to, payload.to_vec()));
    }

    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        None
    }
}

fn server() -> Server {
    let geometry = geometry(&[[-50.0, -50.0, 50.0, 50.0]], &[]);
    Server::new(Simulation::new(
        world(&geometry, walker()),
        walker(),
        Tick(100),
    ))
}

fn address(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

/// One tick at `seconds`, and what each datagram says.
fn tick(server: &mut Server, seconds: u64) -> Vec<(u16, Tick, Vec<ZoneEntity>)> {
    let mut sent = Sent::default();
    server.tick(Duration::from_secs(seconds), Tick(0), &mut sent);
    sent.0
        .iter()
        .map(|(to, payload)| {
            let FromZone::States { tick, states } = FromZone::decode(payload).expect("states");
            (to.port(), tick, states)
        })
        .collect()
}

#[test]
fn every_gateway_that_listens_gets_the_states_until_it_stops_asking() {
    let mut server = server();
    assert_eq!(tick(&mut server, 0), []);
    for port in [1, 2] {
        server.receive(
            Duration::from_secs(1),
            address(port),
            &ToZone::Listen.encode(),
        );
    }
    // With nobody in the world, the tick is still news.
    let sent = tick(&mut server, 1);
    assert_eq!(
        sent,
        [(1, Tick(102), Vec::new()), (2, Tick(102), Vec::new())]
    );
    server.receive(Duration::from_secs(3), address(2), &ToZone::Listen.encode());
    let ports: Vec<u16> = tick(&mut server, 4).iter().map(|sent| sent.0).collect();
    assert_eq!(ports, [2]);
}

#[test]
fn an_input_comes_back_in_the_states_and_noise_does_not() {
    let mut server = server();
    let now = Duration::ZERO;
    server.receive(now, address(1), &ToZone::Listen.encode());
    server.receive(now, address(1), b"noise that is not a message");
    let input = ToZone::Input {
        entity: EntityId(7),
        connection: ConnectionId(3),
        sequence: Sequence(9),
        seen: Tick(100),
        wish: Wish::new(1.0, 0.0).expect("finite"),
        shots: Shots::NONE,
    };
    server.receive(now, address(1), &input.encode());
    let sent = tick(&mut server, 0);
    let [(1, _, states)] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].state.id, EntityId(7));
    assert_eq!(
        states[0].controlled,
        Some(Controlled {
            connection: ConnectionId(3),
            sequence: Sequence(9),
            shot: ShotNumber(0)
        })
    );
}

#[test]
fn the_figures_are_the_median_the_99th_in_100_and_the_worst() {
    let mut figures = Figures::default();
    assert_eq!(figures.take(), None);
    for ms in (1..=200).rev() {
        figures.add(Duration::from_millis(ms));
    }
    let report = figures.take().expect("ticks");
    assert_eq!(report.median, Duration::from_millis(100));
    assert_eq!(report.high, Duration::from_millis(198));
    assert_eq!(report.worst, Duration::from_millis(200));
    assert_eq!(figures.take(), None);
}
