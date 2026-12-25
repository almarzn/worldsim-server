//! The real client against the real gateway, on a network in memory that goes wrong.
#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::{collections::BTreeMap, net::SocketAddr, time::Duration};

use worldsim_core::{EntityId, EntityState, Tick, Vec3};
use worldsim_gateway::{Config, Gateway};
use worldsim_network::{
    Client, Connection, Datagrams, Faults, FromZone, MemoryNetwork, MemorySocket, ToZone,
    ZoneEntity,
};
use worldsim_snapshots::{Faults as StoreFaults, MemoryStore};

const STEP: Duration = Duration::from_millis(10);

fn address(n: u8) -> SocketAddr {
    SocketAddr::from(([10, 0, 0, n], 4000))
}

struct Server {
    gateway: Gateway<Box<dyn FnMut() -> u64>>,
    players: MemorySocket,
    zone_side: MemorySocket,
    address: SocketAddr,
    /// How far its clock is behind the right time.
    behind: Duration,
}

/// A zone that only knows who sent input, and stands each entity one meter from the one before. It does two things
/// as a zone server does: it ignores input sent before the player saw a tick since its load, and it removes an entity
/// that has had no input for 10 s.
struct Zone {
    socket: MemorySocket,
    gateways: Vec<SocketAddr>,
    entities: Vec<ZoneEntity>,
    /// When each entity last had input.
    heard: BTreeMap<EntityId, Duration>,
    /// The tick that it started at.
    load: Tick,
    silent: bool,
    /// No input reaches it.
    deaf: bool,
}

struct World {
    net: MemoryNetwork,
    store: MemoryStore,
    now: Duration,
    zone: Zone,
    servers: Vec<Server>,
    clients: Vec<(Client, MemorySocket)>,
}

impl World {
    fn new(faults: Faults, gateways: u8) -> Self {
        Self::with_seed(3, faults, gateways)
    }

    fn with_seed(seed: u64, faults: Faults, gateways: u8) -> Self {
        let net = MemoryNetwork::new(seed, faults);
        let now = Duration::from_secs(1_700_000_000);
        net.advance(now);
        let zone_address = address(100);
        let slow = StoreFaults {
            lost: faults.lost / 5,
            longest_delay: Duration::from_millis(10),
        };
        let store = MemoryStore::new(seed, slow);
        store.advance(now);
        let servers = (0..gateways)
            .map(|n| {
                let mut state = u64::from(n) + 11;
                let random: Box<dyn FnMut() -> u64> = Box::new(move || {
                    state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
                    state
                });
                let config = Config {
                    zone: zone_address,
                    most_players: 10,
                    threads: 1,
                };
                Server {
                    gateway: Gateway::new(config, random, Box::new(store.client())),
                    players: net.socket(address(200 + n)),
                    zone_side: net.socket(address(150 + n)),
                    address: address(200 + n),
                    behind: Duration::ZERO,
                }
            })
            .collect();
        Self {
            zone: Zone::start(net.socket(zone_address), now),
            net,
            store,
            now,
            servers,
            clients: Vec::new(),
        }
    }

    /// Another program with the same address, that knows nothing.
    fn restart_gateway(&mut self, n: usize) {
        let mut state = 1234_u64;
        let random = move || {
            state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
            state
        };
        let config = Config {
            zone: address(100),
            most_players: 10,
            threads: 1,
        };
        let store = Box::new(self.store.client());
        self.servers[n].gateway = Gateway::new(config, Box::new(random), store);
    }

    fn connect(&mut self, entity: u64, first_gateway: usize) -> usize {
        let n = self.clients.len();
        let mut gateways: Vec<SocketAddr> = self.servers.iter().map(|s| s.address).collect();
        gateways.rotate_left(first_gateway);
        let client = Client::new(EntityId(entity), gateways, n as u64 + 1);
        let socket = self.net.socket(address(u8::try_from(n).unwrap() + 1));
        self.clients.push((client, socket));
        n
    }

    fn run(&mut self, time: Duration) {
        let end = self.now + time;
        while self.now < end {
            self.now += STEP;
            self.net.advance(self.now);
            self.store.advance(self.now);
            self.zone.step(self.now);
            for server in &mut self.servers {
                server.gateway.step(
                    self.now.saturating_sub(server.behind),
                    &mut server.players,
                    &mut server.zone_side,
                );
            }
            for (client, socket) in &mut self.clients {
                client.update(self.now, socket);
            }
        }
    }

    /// The client `n` sees itself and every other entity.
    fn sees_all(&self, n: usize) -> bool {
        let view = self.clients[n].0.view();
        view.own().is_some() && view.others().count() + 1 == self.zone.entities.len()
    }

    fn connection(&self, n: usize) -> Connection {
        self.clients[n].0.view().connection()
    }
}

fn tick_at(now: Duration) -> Tick {
    Tick(u64::try_from(now.as_millis() / 50).unwrap())
}

impl Zone {
    fn start(socket: MemorySocket, now: Duration) -> Self {
        Self {
            socket,
            gateways: Vec::new(),
            entities: Vec::new(),
            heard: BTreeMap::new(),
            load: tick_at(now),
            silent: false,
            deaf: false,
        }
    }

    fn step(&mut self, now: Duration) {
        while let Some((from, bytes)) = self.socket.receive() {
            match ToZone::decode(&bytes).unwrap() {
                ToZone::Listen => {
                    if !self.gateways.contains(&from) {
                        self.gateways.push(from);
                    }
                }
                ToZone::Input {
                    entity,
                    connection,
                    sequence,
                    seen,
                    ..
                } => {
                    if !self.deaf && seen >= self.load {
                        self.heard.insert(entity, now);
                        self.apply(entity, connection, sequence);
                    }
                }
            }
        }
        let heard = &self.heard;
        self.entities
            .retain(|one| now.saturating_sub(heard[&one.state.id]) < 10 * SECOND);
        // One tick each 50 ms.
        if self.silent || now.as_millis() % 50 != 0 {
            return;
        }
        let tick = tick_at(now);
        let states = self.entities.clone();
        for datagram in (FromZone::States { tick, states }).encode() {
            for &gateway in &self.gateways {
                self.socket.send(gateway, &datagram);
            }
        }
    }

    fn apply(
        &mut self,
        id: EntityId,
        connection: worldsim_network::ConnectionId,
        sequence: worldsim_network::Sequence,
    ) {
        let found = self.entities.iter().position(|one| one.state.id == id);
        let found = found.unwrap_or_else(|| {
            let along = f32::from(u8::try_from(self.entities.len()).unwrap());
            self.entities.push(ZoneEntity {
                state: EntityState {
                    id,
                    position: Vec3::new(along, 0.0, 0.0),
                    velocity: Vec3::new(0.0, 0.0, 0.0),
                    heading: 0.0,
                },
                controlled: None,
            });
            self.entities.len() - 1
        });
        let entity = &mut self.entities[found];
        if entity
            .controlled
            .is_none_or(|held| (connection, sequence) > held)
        {
            entity.controlled = Some((connection, sequence));
        }
    }
}

fn bad_network() -> Faults {
    Faults {
        lost: 10,
        repeated: 10,
        longest_delay: Duration::from_millis(80),
    }
}

const SECOND: Duration = Duration::from_secs(1);

#[test]
fn players_see_each_other_and_nobody_blinks_on_a_bad_network() {
    let mut world = World::new(bad_network(), 1);
    for entity in 1..=5 {
        world.connect(entity, 0);
    }
    world.run(2 * SECOND);
    for step in 0..1000 {
        world.run(STEP);
        for n in 0..5 {
            assert!(world.sees_all(n), "client {n} at step {step}");
            assert!(world.clients[n].0.view().applied().is_some());
        }
    }
}

#[test]
fn players_come_back_through_another_gateway_when_theirs_dies() {
    let mut world = World::new(bad_network(), 2);
    let first = world.connect(1, 0);
    let second = world.connect(2, 1);
    world.run(2 * SECOND);
    let before = world.clients[first].0.view().applied();
    world.servers.remove(0);
    world.run(3 * SECOND);
    for n in [first, second] {
        assert_eq!(world.connection(n), Connection::Connected);
        assert!(world.sees_all(n));
    }
    assert!(world.clients[first].0.view().applied() > before);
}

#[test]
fn a_second_device_takes_over_and_the_first_stays_out() {
    for other_gateway in [0, 1] {
        let mut world = World::new(bad_network(), 2);
        let phone = world.connect(1, 0);
        world.run(2 * SECOND);
        let computer = world.connect(1, other_gateway);
        world.run(20 * SECOND);
        assert_eq!(world.connection(phone), Connection::Replaced);
        assert_eq!(world.connection(computer), Connection::Connected);
        assert!(world.clients[computer].0.view().applied().is_some());
    }
}

/// The numbers of the connections come from the store, so the clocks do not matter.
#[test]
fn with_one_gateway_an_hour_behind_a_player_still_changes_gateway() {
    for seed in 0..50 {
        for late_gateway in [0, 1] {
            let mut world = World::with_seed(seed, bad_network(), 2);
            world.servers[late_gateway].behind = 3600 * SECOND;
            let n = world.connect(1, 0);
            world.run(2 * SECOND);
            let before = world.clients[n].0.view().applied();
            assert!(before.is_some(), "seed {seed}");
            world.servers.remove(0);
            let end = world.now + 4 * SECOND;
            while world.now < end {
                world.run(STEP);
                assert_ne!(world.connection(n), Connection::Replaced, "seed {seed}");
            }
            let view = world.clients[n].0.view();
            assert_eq!(view.connection(), Connection::Connected, "seed {seed}");
            assert!(view.applied() > before, "seed {seed}");
            // The zone applies what it sends now.
            let applied = view.applied();
            world.run(SECOND);
            assert!(world.clients[n].0.view().applied() > applied, "seed {seed}");
        }
    }
}

#[test]
fn with_one_gateway_an_hour_behind_a_second_device_still_takes_over() {
    for seed in 0..50 {
        for late_gateway in [0, 1] {
            let mut world = World::with_seed(seed, bad_network(), 2);
            world.servers[late_gateway].behind = 3600 * SECOND;
            let phone = world.connect(1, 0);
            world.run(2 * SECOND);
            let computer = world.connect(1, 1);
            world.run(2 * SECOND);
            for _ in 0..100 {
                world.run(5 * STEP);
                assert_eq!(world.connection(phone), Connection::Replaced, "seed {seed}");
                assert_eq!(
                    world.connection(computer),
                    Connection::Connected,
                    "seed {seed}"
                );
            }
            let before = world.clients[computer].0.view().applied();
            assert!(before.is_some(), "seed {seed}");
            world.run(SECOND);
            assert!(
                world.clients[computer].0.view().applied() > before,
                "seed {seed}"
            );
        }
    }
}

/// A gateway that restarts with an earlier clock knows nothing yet when its players come back.
#[test]
fn a_gateway_that_restarts_with_an_earlier_clock_keeps_its_players() {
    for seed in 0..50 {
        let mut world = World::with_seed(seed, bad_network(), 1);
        let n = world.connect(1, 0);
        world.run(2 * SECOND);
        world.restart_gateway(0);
        world.servers[0].behind = 3600 * SECOND;
        let before = world.clients[n].0.view().applied();
        world.run(2 * SECOND);
        assert_eq!(world.connection(n), Connection::Connected, "seed {seed}");
        assert!(world.clients[n].0.view().applied() > before, "seed {seed}");
    }
}

#[test]
fn a_silent_zone_disconnects_nobody() {
    let mut world = World::new(bad_network(), 1);
    world.connect(1, 0);
    world.run(2 * SECOND);
    world.zone.silent = true;
    for _ in 0..2000 {
        world.run(STEP);
        assert_eq!(world.connection(0), Connection::Connected);
    }
    world.zone.silent = false;
    world.run(SECOND);
    assert!(world.sees_all(0));
}

/// A phone that changes network keeps its port or not, but not its address.
#[test]
fn a_client_whose_address_changes_is_back_at_once() {
    let mut world = World::new(Faults::NONE, 1);
    let n = world.connect(1, 0);
    world.run(2 * SECOND);
    world.clients[n].1 = world.net.socket(address(50));
    world.run(SECOND / 2);
    assert_eq!(world.connection(n), Connection::Connected);
    assert!(world.sees_all(n));
}

#[test]
fn players_appear_in_an_empty_zone() {
    let mut world = World::new(bad_network(), 1);
    world.connect(1, 0);
    world.run(SECOND);
    assert!(world.sees_all(0));
}

#[test]
fn players_come_back_by_themselves_when_the_zone_restarts_empty() {
    let mut world = World::new(bad_network(), 1);
    for entity in 1..=3 {
        world.connect(entity, 0);
    }
    world.run(2 * SECOND);
    for down in [3 * SECOND, SECOND / 2, SECOND / 10] {
        world.zone.silent = true;
        world.run(down);
        world.zone = Zone::start(world.net.socket(address(100)), world.now);
        world.run(2 * SECOND);
        for n in 0..3 {
            assert_eq!(world.connection(n), Connection::Connected);
            assert!(world.sees_all(n), "client {n} after {down:?}");
        }
    }
}

#[test]
fn the_world_stays_on_screen_while_the_zone_is_dead_and_when_a_new_one_starts() {
    let mut world = World::new(Faults::NONE, 1);
    for entity in 1..=3 {
        world.connect(entity, 0);
    }
    world.run(2 * SECOND);
    let nobody_blinks = |world: &mut World, time| {
        let end = world.now + time;
        while world.now < end {
            world.run(STEP);
            for (n, (client, _)) in world.clients.iter().enumerate() {
                let view = client.view();
                let seen = usize::from(view.own().is_some()) + view.others().count();
                assert_eq!(seen, 3, "client {n}");
            }
        }
    };
    world.zone.silent = true;
    nobody_blinks(&mut world, 6 * SECOND);
    world.zone = Zone::start(world.net.socket(address(100)), world.now);
    nobody_blinks(&mut world, 2 * SECOND);
    assert_eq!(world.zone.entities.len(), 3);
    assert!((0..3).all(|n| world.clients[n].0.view().tick() > world.zone.load));
}

/// Alone or not, a player whose phone sleeps long enough to be removed is back when it wakes.
#[test]
fn a_player_removed_for_silence_plays_again() {
    for others in [0, 1] {
        let mut world = World::new(bad_network(), 1);
        world.connect(1, 0);
        for entity in 0..others {
            world.connect(2 + entity, 0);
        }
        world.run(2 * SECOND);
        let (client, socket) = world.clients.remove(0);
        world.run(12 * SECOND);
        assert_eq!(world.zone.entities.len(), usize::try_from(others).unwrap());
        world.clients.insert(0, (client, socket));
        world.run(2 * SECOND);
        assert_eq!(world.connection(0), Connection::Connected);
        assert!(world.sees_all(0), "with {others} others");
    }
}

/// The zone can also remove a player who is still connected, when its input stops reaching the zone.
#[test]
fn a_player_whose_input_was_lost_on_the_way_to_the_zone_plays_again() {
    let mut world = World::new(Faults::NONE, 1);
    world.connect(1, 0);
    world.run(2 * SECOND);
    world.zone.deaf = true;
    world.run(12 * SECOND);
    assert_eq!(world.zone.entities.len(), 0);
    world.zone.deaf = false;
    world.run(SECOND);
    assert!(world.sees_all(0));
}
