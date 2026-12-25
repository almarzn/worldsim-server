//! How long one tick takes with many walkers in a made-up city.
//!
//! `cargo run --release -p worldsim-zone-server --example load`

#![expect(
    clippy::print_stdout,
    clippy::expect_used,
    clippy::panic,
    clippy::disallowed_methods,
    reason = "a measurement: it reads the real clock, prints, and stops at the first surprise"
)]

use std::{
    net::{SocketAddr, UdpSocket},
    time::{Duration, Instant},
};

use worldsim_core::{EntityId, Tick, Vec3, Wish};
use worldsim_navigation::{Agent, Geometry, Mesh, Navmesh, RapierCollisions, Solid};
use worldsim_network::{ConnectionId, Datagrams, Sequence, ToZone};
use worldsim_zone_server::{Body, Figures, Input, Server, Simulation, World};

/// Half the side of the city, in meters.
const HALF: f32 = 500.0;
/// From one building to the next. Streets are what the building leaves.
const PITCH: f32 = 24.0;
const WARM_UP: u32 = 600;
const MEASURED: u32 = 600;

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

fn world(geometry: &Geometry, body: Body) -> World {
    let agent = Agent {
        radius: body.radius(),
        height: body.height(),
        step: 0.4,
        slope: std::f32::consts::FRAC_PI_4,
    };
    World {
        collisions: Box::new(RapierCollisions::new(geometry)),
        paths: Box::new(Navmesh::new(geometry, &agent).expect("paths")),
        start: Vec3::default(),
    }
}

/// The wish of a walker: a direction that it keeps for about 4 s.
fn wish(entity: u32, tick: u32) -> Wish {
    let turn = (tick + entity * 7) / 80;
    let mixed = entity
        .wrapping_mul(2_654_435_761)
        .wrapping_add(turn.wrapping_mul(40_503));
    let [_, _, high, low] = mixed.wrapping_mul(2_246_822_519).to_be_bytes();
    let angle =
        f32::from(u16::from_be_bytes([high, low])) / f32::from(u16::MAX) * std::f32::consts::TAU;
    Wish::new(angle.cos(), angle.sin()).expect("finite")
}

fn input(packet: &[u8]) -> Input {
    let Ok(ToZone::Input {
        entity,
        connection,
        sequence,
        seen,
        wish,
    }) = ToZone::decode(packet)
    else {
        panic!("not an input");
    };
    Input {
        entity,
        connection: connection.0,
        sequence: sequence.0,
        seen,
        wish,
    }
}

/// The time this thread has run, which other programs on the machine do not stretch.
fn running() -> Duration {
    let stat = std::fs::read_to_string("/proc/thread-self/schedstat").expect("Linux");
    let nanos = stat.split_whitespace().next().expect("a time");
    Duration::from_nanos(nanos.parse().expect("nanoseconds"))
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

fn measure(geometry: &Geometry, walkers: u32, gateways: u16) {
    let body = Body::new(0.4, 1.8, 4.0).expect("a body");
    let mut server = Server::new(Simulation::new(world(geometry, body), body, Tick(0)));
    // A second simulation with the same inputs, to time the walking alone.
    let mut alone = Simulation::new(world(geometry, body), body, Tick(0));
    // Nobody reads these sockets: the system drops what does not fit.
    let sinks: Vec<UdpSocket> = (0..gateways)
        .map(|_| UdpSocket::bind("127.0.0.1:0").expect("a socket"))
        .collect();
    let mut wire = Wire {
        socket: UdpSocket::bind("127.0.0.1:0").expect("a socket"),
        first: None,
        datagrams: 0,
        bytes: 0,
    };

    let [mut receive, mut step, mut encode, mut send, mut tick] =
        std::array::from_fn(|_| Figures::default());
    let mut appearing = Duration::ZERO;
    let mut cpu = Figures::default();
    for number in 1..=WARM_UP + MEASURED {
        let now = Duration::from_millis(u64::from(number) * 50);
        let packets: Vec<Vec<u8>> = (0..walkers)
            .map(|entity| {
                ToZone::Input {
                    entity: EntityId(entity.into()),
                    connection: ConnectionId(1),
                    sequence: Sequence(number),
                    seen: Tick(u64::from(number)),
                    wish: wish(entity, number),
                }
                .encode()
            })
            .collect();
        // As the server reads them, rounding included.
        let inputs: Vec<Input> = packets.iter().map(|packet| input(packet)).collect();
        for sink in &sinks {
            let gateway = sink.local_addr().expect("an address");
            server.receive(now, gateway, &ToZone::Listen.encode());
        }

        let began = Instant::now();
        for packet in &packets {
            server.receive(now, SocketAddr::from(([127, 0, 0, 1], 1)), packet);
        }
        let received = began.elapsed();

        let began = Instant::now();
        alone.step(Tick(u64::from(number)), &inputs);
        let walked = began.elapsed();

        wire.first = None;
        let ran = running();
        let began = Instant::now();
        server.tick(now, Tick(u64::from(number)), &mut wire);
        let whole = began.elapsed();
        let ran = running().saturating_sub(ran);
        let first = wire.first.expect("states sent").duration_since(began);

        if number == 1 {
            appearing = whole;
        }
        if number > WARM_UP {
            receive.add(received);
            step.add(walked);
            encode.add(first.saturating_sub(walked));
            send.add(whole.saturating_sub(first));
            tick.add(received + whole);
            cpu.add(ran);
        }
    }

    assert_eq!(server.simulation().walkers().len(), walkers as usize);
    assert!(
        server.simulation().walkers().eq(alone.walkers()),
        "the two differ"
    );
    let (mut far, mut moving) = (0.0_f32, 0);
    for walker in server.simulation().walkers() {
        let state = walker.state;
        far = far.max(state.position.x.hypot(state.position.y));
        moving += u32::from(state.velocity.x.hypot(state.velocity.y) > 2.0);
    }
    let ticks = u64::from(WARM_UP + MEASURED);
    println!(
        "{walkers} walkers, {gateways} gateway(s): {} datagrams and {} KB per tick, \
         farthest {far:.0} m, {moving} at more than half speed",
        wire.datagrams / ticks,
        wire.bytes / ticks / 1000
    );
    println!("  all appearing at once: {appearing:.1?}");
    for (what, figures) in [
        ("tick (receive + step + encode + send)", &mut tick),
        ("  CPU time of step + encode + send", &mut cpu),
        ("  receive and decode", &mut receive),
        ("  step", &mut step),
        ("  encode", &mut encode),
        ("  send", &mut send),
    ] {
        println!("  {what:<40} {}", figures.take().expect("ticks"));
    }
}

fn main() {
    let geometry = city();
    let sizes: Vec<u32> = std::env::args()
        .skip(1)
        .filter_map(|n| n.parse().ok())
        .collect();
    let sizes = if sizes.is_empty() {
        vec![1_000, 5_000, 10_000]
    } else {
        sizes
    };
    println!(
        "load average before: {}",
        std::fs::read_to_string("/proc/loadavg").expect("Linux")
    );
    for walkers in sizes {
        measure(&geometry, walkers, 1);
    }
}
