//! What the zone server keeps when it dies, when it is cut off from the store, and when a player leaves.

#![allow(
    clippy::expect_used,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;

use std::{net::SocketAddr, time::Duration};

use common::{geometry, walker, world};
use worldsim_core::{EntityId, Tick, Vec3, Wish, ZoneId};
use worldsim_network::{ConnectionId, Datagrams, Sequence, ToZone};
use worldsim_snapshots::{Connection, Faults, Key, MemoryStore, Question, Record, SnapshotStore};
use worldsim_zone_server::{Keeper, Server, Simulation, Walker};

const PLAYER: EntityId = EntityId(7);
const EAST: (f32, f32) = (1.0, 0.0);
const NORTH: (f32, f32) = (0.0, 1.0);

struct Nowhere;

impl Datagrams for Nowhere {
    fn send(&mut self, _: SocketAddr, _: &[u8]) {}

    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        None
    }
}

/// The time and the store go on whatever happens to the servers.
struct Run {
    store: MemoryStore,
    tick: u64,
    servers: u64,
}

impl Run {
    fn new() -> Self {
        let faults = Faults {
            lost: 0,
            longest_delay: Duration::from_millis(20),
        };
        Self {
            store: MemoryStore::new(1, faults),
            tick: 1000,
            servers: 0,
        }
    }

    fn server(&mut self) -> (Server, impl Fn(bool) + use<>) {
        self.servers += 1;
        let store = self.store.client();
        let cable = store.cable();
        let ground = geometry(&[[-50.0, -50.0, 50.0, 50.0]], &[]);
        let simulation = Simulation::new(world(&ground, walker()), walker(), Tick(self.tick));
        let keeper = Keeper::new(ZoneId(0), self.servers, Box::new(store));
        (Server::kept(simulation, keeper), cable)
    }

    fn now(&self) -> Duration {
        Duration::from_millis(50) * u32::try_from(self.tick).expect("a short test")
    }

    /// One tick of each server, each with these inputs: of a connection, seen at a tick, with a wish.
    fn tick(&mut self, servers: &mut [&mut Server], inputs: &[(u64, u64, (f32, f32))]) {
        self.tick += 1;
        self.store.advance(self.now());
        for server in servers {
            for &(connection, seen, (east, north)) in inputs {
                let input = ToZone::Input {
                    entity: PLAYER,
                    connection: ConnectionId(connection),
                    sequence: Sequence(u32::try_from(self.tick).expect("a short test")),
                    seen: Tick(seen),
                    wish: Wish::new(east, north).expect("finite"),
                };
                let from = SocketAddr::from(([127, 0, 0, 1], 1));
                server.receive(self.now(), from, &input.encode());
            }
            server.tick(self.now(), Tick(self.tick), &mut Nowhere);
        }
    }

    /// The player walks through this connection.
    fn walk(&mut self, server: &mut Server, seconds: u64, connection: u64, way: (f32, f32)) {
        for _ in 0..seconds * 20 {
            let seen = server.simulation().tick().0;
            self.tick(&mut [server], &[(connection, seen, way)]);
        }
    }

    fn wait(&mut self, server: &mut Server, seconds: u64) {
        for _ in 0..seconds * 20 {
            self.tick(&mut [server], &[]);
        }
    }

    fn connection(&mut self, number: u64) {
        let mut client = self.store.client();
        let key = Key::Connection(PLAYER);
        client.ask(Question::Write {
            key,
            over: self.store.record(key).map(|record| record.version),
            value: Connection(number).encode(),
        });
        self.store.advance(self.now() + Duration::from_millis(40));
    }
}

fn player(server: &Server) -> Option<Walker> {
    server.simulation().walkers().next()
}

fn place(server: &Server) -> Vec3 {
    player(server).expect("the player is there").state.position
}

fn apart(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

#[test]
fn after_a_crash_the_player_is_where_the_last_save_was() {
    let mut run = Run::new();
    let (mut first, _) = run.server();
    run.walk(&mut first, 9, 1, EAST);
    let before = place(&first);
    assert!(before.x > 25.0, "{before:?}");
    drop(first);

    let (mut second, _) = run.server();
    run.wait(&mut second, 4);
    // The first server could still be running.
    assert!(!second.runs());
    run.wait(&mut second, 3);
    assert!(second.runs());
    // It walks 4 m per second, and a save is 5 s old at most.
    let after = place(&second);
    assert!(apart(before, after) <= 21.0, "{before:?} {after:?}");
    assert!(after.x > 4.0, "{after:?}");
}

#[test]
fn a_player_who_left_comes_back_where_they_were() {
    let mut run = Run::new();
    let (mut server, _) = run.server();
    run.walk(&mut server, 5, 1, NORTH);
    let before = player(&server).expect("there").state;
    run.wait(&mut server, 11);
    assert_eq!(player(&server), None);

    // Also after a crash, which does not bring back someone who is away.
    drop(server);
    let (mut server, _) = run.server();
    run.wait(&mut server, 8);
    assert!(server.runs());
    assert_eq!(player(&server), None);
    run.walk(&mut server, 1, 2, (0.0, 0.0));
    let after = player(&server).expect("back").state;
    assert!(apart(before.position, after.position) < 2.1);
    assert!((before.heading - after.heading).abs() < 1e-6);
}

#[test]
fn a_server_cut_off_from_the_store_stops_before_the_next_one_starts() {
    let mut run = Run::new();
    let (mut first, cable) = run.server();
    run.walk(&mut first, 7, 1, EAST);
    let (mut second, _) = run.server();
    cable(false);
    let mut seen = [false, false];
    for step in 0..400 {
        // It hears the store again, once it is too late.
        if step == 200 {
            cable(true);
        }
        let tick = run.tick;
        run.tick(&mut [&mut first, &mut second], &[(1, tick, EAST)]);
        let has = [&first, &second].map(|server| player(server).is_some());
        assert_ne!(has, [true, true], "step {step}");
        seen = [seen[0] | has[0], seen[1] | has[1]];
    }
    assert_eq!(seen, [true, true]);
    assert!(!first.runs() && second.runs());
}

#[test]
fn after_a_crash_an_earlier_connection_does_not_move_the_player() {
    let mut run = Run::new();
    let (mut first, _) = run.server();
    run.connection(5);
    run.walk(&mut first, 6, 5, (0.0, 0.0));
    drop(first);
    let (mut second, _) = run.server();
    run.wait(&mut second, 7);
    let before = place(&second);
    run.walk(&mut second, 1, 4, EAST);
    assert_eq!(place(&second), before);
    assert_eq!(player(&second).map(|walker| walker.connection), Some(5));
    run.walk(&mut second, 1, 5, EAST);
    assert!(apart(place(&second), before) > 2.0);
}

#[test]
fn a_store_that_says_nothing_never_makes_a_tick_wait_and_stops_the_zone() {
    let mut run = Run::new();
    let (mut server, _) = run.server();
    run.walk(&mut server, 6, 1, EAST);
    run.store.set_up(false);
    let before = run.tick;
    run.walk(&mut server, 2, 1, EAST);
    assert_eq!(server.simulation().tick(), Tick(before + 40));
    run.wait(&mut server, 2);
    assert!(!server.runs());
    assert_eq!(player(&server), None);
    // The lease is still its own, so it takes the zone back at once.
    run.store.set_up(true);
    run.wait(&mut server, 1);
    assert!(server.runs());
    assert!(place(&server).x > 4.0);
}
