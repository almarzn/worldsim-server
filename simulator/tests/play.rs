//! The relay against a stand-in server, the web server over real sockets, and the outline of a map.

#![expect(
    clippy::unwrap_used,
    reason = "a test helper that fails, fails the test"
)]

mod play_support;

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    time::Duration,
};

use play_support::{Server, TOP_SPEED};
use worldsim_core::{
    Board, EntityId, EntityState, Health, KindId, Lean, Motion, StanceId, Tick, Vec3,
};
use worldsim_navigation::{Geometry, Mesh, Solid};
use worldsim_network::{Faults, MemoryNetwork, MemorySocket};
use worldsim_simulator::play::{
    FromPage, Link, Relay, ToPage, outline,
    server::{self, Head},
};

fn address(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

struct World {
    network: MemoryNetwork,
    server: Server<MemorySocket>,
    now: Duration,
}

struct Player {
    relay: Relay,
    socket: MemorySocket,
    told: Option<ToPage>,
}

impl World {
    fn new() -> Self {
        let network = MemoryNetwork::new(1, Faults::NONE);
        let server = Server::new(network.socket(address(1)));
        Self {
            network,
            server,
            now: Duration::ZERO,
        }
    }

    fn player(&self, port: u16, seed: u64) -> Player {
        Player {
            relay: Relay::new(EntityId(1), vec![address(1)], seed),
            socket: self.network.socket(address(port)),
            told: None,
        }
    }

    /// Lets `milliseconds` pass. `wish` is what the page of the first player repeats, if anything.
    fn pass(&mut self, milliseconds: u64, players: &mut [&mut Player], wish: Option<(f32, f32)>) {
        for passed in (0..milliseconds).step_by(10) {
            self.now += Duration::from_millis(10);
            self.network.advance(self.now);
            self.server.update(self.now);
            if let (Some((east, north)), true) = (wish, passed % 200 == 0) {
                players[0].relay.hear(self.now, walk(east, north, 0));
            }
            for player in players.iter_mut() {
                if let Some(told) = player.relay.update(self.now, &mut player.socket) {
                    player.told = Some(told);
                }
            }
        }
    }
}

fn walk(east: f32, north: f32, stance: u16) -> FromPage {
    FromPage::Wish {
        east,
        north,
        stance,
        choice: 0,
    }
}

impl Player {
    fn told(&self) -> &ToPage {
        self.told.as_ref().unwrap()
    }
}

#[test]
fn a_wish_of_the_page_moves_the_player_and_the_page_hears_how_far_behind_the_state_is() {
    let mut world = World::new();
    let mut player = world.player(2, 1);
    world.pass(1000, &mut [&mut player], Some((1.0, 0.0)));
    let told = player.told();
    assert_eq!(told.link, Link::Connected);
    let (x, y, east, ..) = told.own.unwrap();
    assert!(
        x > 4.0 && y.abs() < 0.01 && (east - TOP_SPEED).abs() < 0.01,
        "{told:?}"
    );
    // One input goes every 50 ms and one state comes back every 50 ms.
    assert!(
        told.age.unwrap() <= 150 && told.delay.unwrap() <= 100,
        "{told:?}"
    );
    assert!(told.silent <= 60, "{told:?}");
}

#[test]
fn a_page_that_stops_repeating_its_wish_stops_the_player() {
    let mut world = World::new();
    let mut player = world.player(2, 1);
    world.pass(500, &mut [&mut player], Some((0.0, 1.0)));
    world.pass(1000, &mut [&mut player], None);
    let stopped = world.server.position(EntityId(1)).unwrap();
    world.pass(500, &mut [&mut player], None);
    assert_eq!(world.server.position(EntityId(1)).unwrap(), stopped);
    assert!(stopped.y > 2.0 && stopped.y < 6.0, "{stopped:?}");
}

#[test]
fn a_page_that_closes_stops_the_player_at_once() {
    let mut world = World::new();
    let mut player = world.player(2, 1);
    world.pass(500, &mut [&mut player], Some((1.0, 0.0)));
    player.relay.stay();
    world.pass(100, &mut [&mut player], None);
    let wish = world.server.wish_of(EntityId(1)).unwrap();
    assert_eq!((wish.east(), wish.north()), (0.0, 0.0));
}

/// The stance that the server has of the player, and the one that the page is told.
fn stances(world: &World, player: &Player) -> (StanceId, u16) {
    let wished = world.server.wish_of(EntityId(1)).unwrap().stance();
    (wished, player.told().own.unwrap().6)
}

#[test]
fn a_stance_of_the_page_reaches_the_server_and_holds_until_the_page_changes_it() {
    let mut world = World::new();
    let mut player = world.player(2, 1);
    world.pass(300, &mut [&mut player], None);
    player.relay.hear(world.now, walk(1.0, 0.0, 1));
    world.pass(200, &mut [&mut player], None);
    assert_eq!(stances(&world, &player), (StanceId(1), 1));
    // The page says no more: the walk is over, not the stance.
    world.pass(1000, &mut [&mut player], None);
    let wish = world.server.wish_of(EntityId(1)).unwrap();
    assert_eq!((wish.east(), wish.north()), (0.0, 0.0));
    assert_eq!(stances(&world, &player), (StanceId(1), 1));
    player.relay.stay();
    world.pass(200, &mut [&mut player], None);
    assert_eq!(stances(&world, &player), (StanceId(1), 1));
    player.relay.hear(world.now, walk(0.0, 0.0, 0));
    world.pass(200, &mut [&mut player], None);
    assert_eq!(stances(&world, &player), (StanceId(0), 0));
    // A server that was restarted hears of it again, with no word from the page.
    player.relay.hear(world.now, walk(0.0, 0.0, 1));
    world.pass(1000, &mut [&mut player], None);
    world.server = Server::new(world.network.socket(address(1)));
    world.pass(1500, &mut [&mut player], None);
    let wish = world.server.wish_of(EntityId(1)).unwrap();
    assert_eq!(wish.stance(), StanceId(1));
}

/// However late the choice comes, the page can tell a state from before it.
#[test]
fn the_page_is_told_which_of_its_choices_a_state_holds() {
    let mut world = World::new();
    let mut player = world.player(2, 1);
    for (stance, choice) in [(1, 41), (0, 7), (1, 90)] {
        world.pass(500, &mut [&mut player], None);
        let before = player.told().own.unwrap().6;
        player.relay.hear(
            world.now,
            FromPage::Wish {
                east: 0.0,
                north: 0.0,
                stance,
                choice,
            },
        );
        for _ in 0..50 {
            world.pass(10, &mut [&mut player], None);
            let told = player.told();
            let chosen = told.choice == Some(choice);
            let expected = if chosen { stance } else { before };
            assert_eq!(told.own.unwrap().6, expected);
        }
        assert_eq!(player.told().choice, Some(choice));
    }
}

#[test]
fn the_page_is_told_what_each_entity_is_how_it_holds_itself_and_how_healthy_it_is() {
    let mut world = World::new();
    world.server.passers.push(EntityState {
        id: EntityId(7),
        kind: KindId(2),
        stance: StanceId(3),
        health: Health::new(40).unwrap(),
        position: Vec3::new(1.0, 2.0, 0.0),
        velocity: Vec3::default(),
        heading: 0.0,
        lean: Lean::default(),
        aboard: None,
    });
    let mut player = world.player(2, 1);
    world.pass(300, &mut [&mut player], None);
    let told = player.told();
    let (.., kind, stance, health, _) = told.own.unwrap();
    assert_eq!((kind, stance, health), (1, 0, 100));
    let [passer] = told.others[..] else {
        panic!("{told:?}");
    };
    let (id, .., kind, stance, health, _) = passer;
    assert_eq!((id, kind, stance, health), (7, 2, 3, 40));
}

#[test]
fn a_dead_server_is_told_to_the_page_and_the_player_comes_back_by_itself() {
    let mut world = World::new();
    let mut player = world.player(2, 1);
    world.pass(500, &mut [&mut player], None);
    drop(std::mem::replace(
        &mut world.server,
        Server::new(world.network.socket(address(9))),
    ));
    world.pass(1500, &mut [&mut player], None);
    assert_eq!(player.told().link, Link::Connecting);
    assert!(player.told().silent >= 1000, "{:?}", player.told());
    world.server = Server::new(world.network.socket(address(1)));
    world.pass(1500, &mut [&mut player], None);
    assert_eq!(player.told().link, Link::Connected);
}

#[test]
fn another_device_takes_the_player_and_the_page_can_take_it_back() {
    let mut world = World::new();
    let (mut first, mut second) = (world.player(2, 1), world.player(3, 2));
    world.pass(500, &mut [&mut first], None);
    world.pass(500, &mut [&mut first, &mut second], None);
    assert_eq!(first.told().link, Link::Replaced);
    assert_eq!(second.told().link, Link::Connected);
    first
        .relay
        .hear(world.now, FromPage::TakeBack { take_back: true });
    world.pass(500, &mut [&mut first, &mut second], None);
    assert_eq!(first.told().link, Link::Connected);
    assert_eq!(second.told().link, Link::Replaced);
}

#[test]
fn a_shot_of_the_page_is_fired_once_at_chest_height_above_the_ground_of_the_player() {
    let mut world = World::new();
    world.server.ground = 30.0;
    let mut player = world.player(2, 1);
    world.pass(500, &mut [&mut player], None);
    let tick = player.told().tick;
    #[expect(clippy::cast_precision_loss, reason = "a few ticks")]
    let at = tick as f64 - 2.4;
    player.relay.hear(
        world.now,
        FromPage::Shoot {
            shoot: (8.0, -3.0),
            at,
        },
    );
    world.pass(500, &mut [&mut player], None);
    let [shot] = world.server.fired_by(EntityId(1)) else {
        panic!("{:?}", world.server.fired_by(EntityId(1)));
    };
    assert_eq!(shot.at, Vec3::new(8.0, -3.0, 31.2));
    assert_eq!(shot.seen.0, tick - 2);
}

#[test]
fn a_shot_at_a_point_that_is_no_number_is_ignored() {
    let mut world = World::new();
    let mut player = world.player(2, 1);
    world.pass(500, &mut [&mut player], None);
    // A number that is too large for the relay reads as infinite.
    for text in [
        r#"{"shoot":[1e39,0],"at":5}"#,
        r#"{"shoot":[0,-1e39],"at":5}"#,
    ] {
        let heard: FromPage = serde_json::from_str(text).unwrap();
        player.relay.hear(world.now, heard);
    }
    world.pass(500, &mut [&mut player], None);
    assert_eq!(world.server.fired_by(EntityId(1)), []);
}

#[test]
fn the_page_reads_and_writes_these_words() {
    let heard: FromPage = serde_json::from_str(r#"{"east":0.5,"north":-1}"#).unwrap();
    assert_eq!(heard, walk(0.5, -1.0, 0));
    let heard: FromPage = serde_json::from_str(r#"{"east":0,"north":0,"stance":1}"#).unwrap();
    assert_eq!(heard, walk(0.0, 0.0, 1));
    let heard: FromPage = serde_json::from_str(r#"{"take_back":true}"#).unwrap();
    assert_eq!(heard, FromPage::TakeBack { take_back: true });
    let heard: FromPage = serde_json::from_str(r#"{"shoot":[2.5,-4],"at":812.25}"#).unwrap();
    let shoot = FromPage::Shoot {
        shoot: (2.5, -4.0),
        at: 812.25,
    };
    assert_eq!(heard, shoot);
    let mut world = World::new();
    let mut player = world.player(2, 1);
    world.pass(300, &mut [&mut player], None);
    let text = serde_json::to_string(player.told()).unwrap();
    assert!(text.starts_with(r#"{"link":"connected","tick":"#), "{text}");
}

fn head<'a>(host: &'a str, origin: Option<&'a str>, upgrade: bool) -> Head<'a> {
    Head {
        method: "GET",
        path: "/ws",
        host: Some(host),
        origin,
        websocket_key: upgrade.then_some("key"),
    }
}

#[test]
fn only_this_machine_and_this_page_are_answered() {
    let loopback = address(8080);
    let lan = SocketAddr::from(([192, 168, 1, 20], 8080));
    let page = Some("http://localhost:8080");
    assert!(head("localhost:8080", page, true).is_ours(loopback));
    assert!(head("127.0.0.1:8080", Some("http://127.0.0.1:8080"), true).is_ours(loopback));
    assert!(head("localhost:8080", None, false).is_ours(loopback));
    assert!(head("192.168.1.20:8080", Some("http://192.168.1.20:8080"), true).is_ours(lan));
    for (request, reached) in [
        // Another web site.
        (
            head("localhost:8080", Some("http://evil.example"), true),
            loopback,
        ),
        (
            head("localhost:8080", Some("http://localhost:3000"), true),
            loopback,
        ),
        (head("localhost:8080", Some("null"), true), loopback),
        (head("localhost:8080", None, true), loopback),
        // A name of another site that points here.
        (
            head("evil.example:8080", Some("http://evil.example:8080"), true),
            loopback,
        ),
        (head("evil.example:8080", None, false), lan),
        // The address of this machine, when it only listens to itself.
        (
            head("192.168.1.20:8080", Some("http://192.168.1.20:8080"), true),
            loopback,
        ),
    ] {
        assert!(!request.is_ours(reached), "{request:?} at {reached}");
    }
}

#[test]
fn a_head_that_says_its_host_twice_is_refused() {
    let text = "GET / HTTP/1.1\r\nHost: localhost:1\r\nhost: evil.example\r\n\r\n";
    assert_eq!(Head::parse(text), None);
}

fn fetch(server: SocketAddr, host: &str, path: &str, more: &str) -> String {
    let mut stream = TcpStream::connect(server).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nHost: {host}\r\n{more}\r\n").unwrap();
    let mut answer = [0; 4096];
    let mut length = 0;
    // A WebSocket stays open: the head of its answer is enough.
    while !answer[..length].windows(4).any(|end| end == b"\r\n\r\n") {
        let read = stream.read(&mut answer[length..]).unwrap();
        assert_ne!(read, 0);
        length += read;
    }
    String::from_utf8_lossy(&answer[..length]).into_owned()
}

#[test]
fn the_server_serves_the_page_and_refuses_another_site() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = listener.local_addr().unwrap();
    let sockets = server::serve(listener, vec![1, 2, 3]);
    let host = format!("localhost:{}", server.port());
    let upgrade = |origin: &str| {
        format!(
            "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nOrigin: {origin}\r\n"
        )
    };
    let page = fetch(server, &host, "/", "");
    assert!(
        page.starts_with("HTTP/1.1 200") && page.contains("Content-Security-Policy"),
        "{page}"
    );
    // The answer comes in two writes: read until the server closes.
    let mut names = TcpStream::connect(server).unwrap();
    write!(names, "GET /names HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
    let mut answer = String::new();
    names.read_to_string(&mut answer).unwrap();
    let body = answer.split_once("\r\n\r\n").unwrap().1;
    let names: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(names["kinds"][2], "pedestrian", "{answer}");
    assert_eq!(names["stances"][1], "armed", "{answer}");
    let refused = fetch(server, &host, "/ws", &upgrade("http://evil.example"));
    assert!(refused.starts_with("HTTP/1.1 403"), "{refused}");
    let refused = fetch(server, "evil.example", "/map", "");
    assert!(refused.starts_with("HTTP/1.1 403"), "{refused}");
    assert!(sockets.try_recv().is_err());
    let accepted = fetch(server, &host, "/ws", &upgrade(&format!("http://{host}")));
    // The answer that RFC 6455 gives for this key.
    assert!(
        accepted.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="),
        "{accepted}"
    );
    sockets.recv_timeout(Duration::from_secs(5)).unwrap();
}

/// The area that loops cover, by the shoelace formula: a hole turns the other way and counts against.
fn area(loops: &[Vec<[f32; 2]>]) -> f32 {
    loops
        .iter()
        .flat_map(|points| {
            points
                .iter()
                .zip(points.iter().cycle().skip(1))
                .map(|(a, b)| (a[0] * b[1] - b[0] * a[1]) / 2.0)
        })
        .sum()
}

#[test]
fn the_outline_is_the_border_of_the_ground_and_the_top_of_each_obstacle() {
    // A square of 30 m with a hole of 10 m in the middle, as eight triangles that turn either way.
    let vertices: Vec<Vec3> = [0.0, 10.0, 20.0, 30.0]
        .into_iter()
        .flat_map(|y| [0.0, 10.0, 20.0, 30.0].map(|x| Vec3::new(x, y, 0.0)))
        .collect();
    let mut triangles = Vec::new();
    for (column, row) in (0..3).flat_map(|column| (0..3).map(move |row| (column, row))) {
        if (column, row) == (1, 1) {
            continue;
        }
        let corner = row * 4 + column;
        triangles.push([corner, corner + 1, corner + 5]);
        triangles.push([corner, corner + 4, corner + 5]);
    }
    let ground = Mesh::new(vertices, triangles).unwrap();
    let block: Vec<Vec3> = [0.0, 5.0]
        .into_iter()
        .flat_map(|z| {
            [(2.0, 2.0), (6.0, 2.0), (6.0, 5.0), (2.0, 5.0)].map(|(x, y)| Vec3::new(x, y, z))
        })
        .collect();
    let faces = [
        [0, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ];
    let sides = faces
        .iter()
        .flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]])
        .collect();
    let block = Solid::new(Mesh::new(block, sides).unwrap()).unwrap();
    let drawn = outline(&Geometry {
        ground,
        obstacles: vec![block],
    });
    assert_eq!(drawn.ground.len(), 2, "{:?}", drawn.ground);
    assert!(
        (area(&drawn.ground) - 800.0).abs() < 0.1,
        "{:?}",
        drawn.ground
    );
    assert_eq!(drawn.obstacles.len(), 1);
    assert!(
        (area(&drawn.obstacles) - 12.0).abs() < 0.1,
        "{:?}",
        drawn.obstacles
    );
    // Two counts, then per loop its length and 8 bytes for each point.
    let points: usize = drawn
        .ground
        .iter()
        .chain(&drawn.obstacles)
        .map(Vec::len)
        .sum();
    assert_eq!(drawn.encode().len(), 8 + 4 * 3 + 8 * points);
}

const RIDE: EntityId = EntityId(50);

/// A world with a ride that rolls up a slope, and a player of the page at its wheel since the tick 1.
fn at_the_wheel() -> (World, Player) {
    let mut world = World::new();
    world.server.passers.push(EntityState {
        id: RIDE,
        kind: KindId(3),
        stance: StanceId(0),
        health: Health::FULL,
        position: Vec3::new(10.0, 20.0, 5.0),
        velocity: Vec3::new(1.0, 0.0, 0.5),
        heading: 0.0,
        lean: Lean::default(),
        aboard: None,
    });
    world.server.wheel = Some((RIDE, Tick(1)));
    let mut player = world.player(2, 1);
    world.pass(300, &mut [&mut player], None);
    (world, player)
}

fn page(player: &mut Player, now: Duration, message: &str) {
    let message = serde_json::from_str::<FromPage>(message).unwrap();
    player.relay.hear(now, message);
}

/// A drive of the page: 20 times a second, for this long. The server never hears that the ride stands.
fn drive(world: &mut World, player: &mut Player, milliseconds: u64) {
    for sent in 0..milliseconds / 50 {
        let message = r#"{"drive":{"placed":1,"x":11,"y":21,"east":3,"north":4,"heading":0.5}}"#;
        page(player, world.now, message);
        world.pass(50, &mut [player], None);
        if sent > 1 {
            assert_eq!(
                motion(world).velocity,
                Vec3::new(3.0, 4.0, 0.5),
                "after {sent}"
            );
        }
    }
}

fn motion(world: &World) -> Motion {
    let (_, motion) = world.server.rides_of(EntityId(1)).unwrap();
    motion.unwrap()
}

#[test]
fn the_page_is_told_what_it_drives_and_who_is_aboard_what() {
    let (_, player) = at_the_wheel();
    let told = player.told();
    assert_eq!(told.placed, Some(1));
    assert_eq!(told.ride, Some((50, 10.0, 20.0, 1.0, 0.0, 0.0)));
    assert_eq!(told.own.unwrap().8, 50);
    assert_eq!(told.others[0].10, 0);
    let json = serde_json::to_value(told).unwrap();
    assert_eq!(json["placed"], 1);
    assert_eq!(json["ride"][0], 50);
}

#[test]
fn a_page_that_drives_nothing_is_told_so() {
    let mut world = World::new();
    let mut player = world.player(2, 1);
    world.pass(300, &mut [&mut player], None);
    let told = player.told();
    assert_eq!((told.placed, told.ride), (None, None));
    assert_eq!(told.own.unwrap().8, 0);
}

#[test]
fn the_page_boards_and_gets_out_and_no_other_message_does_either() {
    let mut world = World::new();
    let mut player = world.player(2, 1);
    world.pass(300, &mut [&mut player], None);
    let board = |world: &World| world.server.rides_of(EntityId(1)).unwrap().0;
    page(&mut player, world.now, r#"{"board":50}"#);
    world.pass(200, &mut [&mut player], None);
    assert_eq!(board(&world), Some(Board::In(RIDE)));
    assert!(serde_json::from_str::<FromPage>(r#"{"other":1}"#).is_err());
    assert!(serde_json::from_str::<FromPage>("{}").is_err());
    page(&mut player, world.now, r#"{"board":null}"#);
    world.pass(200, &mut [&mut player], None);
    assert_eq!(board(&world), Some(Board::OnFoot));
}

#[test]
fn a_drive_of_the_page_leaves_with_the_height_of_the_ride() {
    let (mut world, mut player) = at_the_wheel();
    drive(&mut world, &mut player, 200);
    let got = motion(&world);
    assert_eq!(got.placed, Tick(1));
    assert_eq!(got.position, Vec3::new(11.0, 21.0, 5.0));
    assert_eq!(got.velocity, Vec3::new(3.0, 4.0, 0.5));
    assert!((got.heading - 0.5).abs() < 0.001);
}

#[test]
fn a_page_that_is_gone_stops_its_ride_and_stays_in_it() {
    let (mut world, mut player) = at_the_wheel();
    page(&mut player, world.now, r#"{"board":50}"#);
    drive(&mut world, &mut player, 200);
    player.relay.stay();
    world.pass(200, &mut [&mut player], None);
    // With no motion, the zone stops the ride where it is.
    let said = world.server.rides_of(EntityId(1)).unwrap();
    assert_eq!(said, (Some(Board::In(RIDE)), None));
}

#[test]
fn a_page_that_stops_driving_stops_its_ride_and_a_wish_that_ends_does_not() {
    let (mut world, mut player) = at_the_wheel();
    player.relay.hear(world.now, walk(1.0, 0.0, 0));
    drive(&mut world, &mut player, 1000);
    assert_eq!(motion(&world).velocity, Vec3::new(3.0, 4.0, 0.5));
    world.pass(1000, &mut [&mut player], None);
    assert_eq!(world.server.rides_of(EntityId(1)).unwrap().1, None);
}
