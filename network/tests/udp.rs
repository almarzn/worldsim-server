//! The real sockets, on the loopback.

use worldsim_core::{
    EntityId, EntityState, Health, KindId, Lean, ShotNumber, StanceId, Tick, Vec3,
};
use worldsim_network::{
    ConnectionId, Controlled, Datagrams, FromZone, MAX_DATAGRAM, Sequence, Udp, ZoneEntity,
    send_at_once,
};

#[test]
fn datagrams_cross_the_loopback_and_long_ones_are_dropped() {
    let any = "127.0.0.1:0".parse().unwrap();
    let mut one = Udp::bind(any).unwrap();
    let mut other = Udp::bind(any).unwrap();
    let to = other.address().unwrap();
    assert_eq!(other.receive(), None);

    // Sent with the plain socket, so that the receiver is what drops it.
    let outsider = std::net::UdpSocket::bind(any).unwrap();
    outsider.send_to(&[1; MAX_DATAGRAM + 1], to).unwrap();
    one.send(to, &[2; MAX_DATAGRAM + 1]);
    one.send(to, &[3; MAX_DATAGRAM]);

    let from = one.address().unwrap();
    let mut got = None;
    for _ in 0..1_000_000 {
        got = other.receive();
        if got.is_some() {
            break;
        }
    }
    assert_eq!(got, Some((from, vec![3; MAX_DATAGRAM])));
    assert_eq!(other.receive(), None);
}

#[test]
fn another_thread_sends_from_the_same_address() {
    let any = "127.0.0.1:0".parse().unwrap();
    let one = Udp::bind(any).unwrap();
    let mut other = Udp::bind(any).unwrap();
    let to = other.address().unwrap();
    let mut second = one.for_another_thread().unwrap();
    std::thread::spawn(move || second.send(to, &[4]))
        .join()
        .unwrap();
    assert_eq!(other.receive(), Some((one.address().unwrap(), vec![4])));
}

/// Two ticks of a full zone, while a gateway is busy with something else.
#[test]
fn a_burst_of_states_waits_for_a_gateway_that_does_not_read() {
    let any = "127.0.0.1:0".parse().unwrap();
    let mut gateway = Udp::bind(any).unwrap();
    let to = gateway.address().unwrap();
    let mut zone = Udp::bind(any).unwrap();
    let states = (0..10_000_u16)
        .map(|n| ZoneEntity {
            state: EntityState {
                id: EntityId(u64::from(n)),
                kind: KindId::default(),
                stance: StanceId::default(),
                health: Health::FULL,
                position: Vec3::new(f32::from(n), 2000.0, 30.0),
                velocity: Vec3::new(1.2, -0.7, 0.0),
                heading: 2.0,
                lean: Lean::default(),
                aboard: None,
            },
            controlled: Some(Controlled {
                connection: ConnectionId(1_700_000_000_000),
                sequence: Sequence(1000),
                shot: ShotNumber(0),
                placed: None,
            }),
        })
        .collect();
    let burst = FromZone::States {
        tick: Tick(34_000_000_000),
        states,
    }
    .encode();
    assert!(burst.len() > 200, "{}", burst.len());
    for datagram in burst.iter().chain(&burst) {
        zone.send(to, datagram);
    }
    let mut got = Vec::new();
    while let Some((_, datagram)) = gateway.receive() {
        got.push(datagram);
    }
    if gateway.small_buffers().is_none() {
        assert!(got.iter().eq(burst.iter().chain(&burst)), "{}", got.len());
    } else {
        // Linux holds 92 unasked, and 184 when it is asked under its usual limit of 208 KiB.
        assert!(got.len() >= 180, "{}", got.len());
    }
}

#[test]
fn a_socket_that_waits_to_read_sends_at_once() {
    let mut other = Udp::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let waits = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    send_at_once(&waits, other.address().unwrap(), &[5]).unwrap();
    assert_eq!(
        other.receive(),
        Some((waits.local_addr().unwrap(), vec![5]))
    );
}
