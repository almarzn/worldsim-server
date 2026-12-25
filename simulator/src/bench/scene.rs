use std::{convert::Infallible, net::SocketAddr, time::Duration};

use worldsim_core::Vec3;
use worldsim_gateway::{Config, Gateway};
use worldsim_navigation::{Ball, Collisions, Contact, Hit, NoPath, Paths};
use worldsim_network::{Datagrams, Faults, MemoryNetwork, MemorySocket};
use worldsim_snapshots::{Faults as StoreFaults, MemoryStore};
use worldsim_zone_server::{Body, Pace, Server, Simulation, World};

use crate::bench::{Crowd, Quality, Recording, Report, Truth, Watch, random::Random};

/// The simulated clock moves 240 times per second: 4 steps for a picture, and 12 for a tick.
const STEPS_PER_SECOND: u64 = 240;
const STEPS_PER_PICTURE: u64 = 4;
const STEPS_PER_TICK: u64 = 12;
/// The clock starts here, since the numbers of the ticks come from it.
const EPOCH: Duration = Duration::from_secs(1_000_000);
/// The world goes on for this long after the last picture, so that every picture is judged.
const AFTERWARDS: u64 = 2;

/// The real zone server and the real gateway in one program, on a simulated clock and network. Same scene, same report
/// (rule 23).
pub struct Scene<'a> {
    pub recording: &'a Recording,
    pub quality: Quality,
    pub watch: Watch,
    pub body: Body,
    pub seconds: u64,
    pub seed: u64,
}

impl Scene<'_> {
    pub fn run(&self, world: World) -> Report {
        let network = MemoryNetwork::new(self.seed, Faults::NONE);
        let [zone_at, gateway_at, inside_at] =
            [1, 2, 3].map(|port| SocketAddr::from(([10, 0, 0, 1], port)));
        let mut zone_socket = network.socket(zone_at);
        let mut players_socket = network.socket(gateway_at);
        let mut inside_socket = network.socket(inside_at);

        let pace = Pace::new(EPOCH);
        let simulation = Simulation::new(world, self.body, pace.tick(Duration::ZERO));
        let mut server = Server::new(simulation);
        let mut random = Random(self.seed);
        let mut gateway = Gateway::new(
            Config {
                zone: zone_at,
                most_players: usize::MAX,
                threads: 1,
            },
            || random.next(),
            Box::new(MemoryStore::new(self.seed, StoreFaults::NONE).client()),
        );
        let mut crowd = Crowd::new(
            self.recording,
            EPOCH,
            vec![gateway_at],
            0,
            self.quality,
            self.watch,
        );
        let mut truth = Truth::default();
        let mut sockets = 0_u32;
        let mut open = || -> Result<MemorySocket, Infallible> {
            sockets += 1;
            let [_, a, b, c] = sockets.to_be_bytes();
            Ok(network.socket(SocketAddr::from(([11, a, b, c], 1))))
        };

        for step in 0..(self.seconds + AFTERWARDS) * STEPS_PER_SECOND {
            let since = Duration::from_nanos(step * 1_000_000_000 / STEPS_PER_SECOND);
            let now = EPOCH + since;
            network.advance(now);
            while let Some((from, payload)) = zone_socket.receive() {
                server.receive(now, from, &payload);
            }
            // As in the zone server, the first tick comes one period after the start.
            if step > 0 && step.is_multiple_of(STEPS_PER_TICK) {
                server.tick(now, pace.tick(since), &mut zone_socket);
                let tick = server.simulation().tick();
                for walker in server.simulation().walkers() {
                    truth.note(tick, &walker.state);
                }
                crowd.judge(now, &mut truth);
            }
            network.advance(now);
            gateway.step(now, &mut players_socket, &mut inside_socket);
            network.advance(now);
            let Ok(()) = crowd.update(now, &mut open);
            if step.is_multiple_of(STEPS_PER_PICTURE) && step < self.seconds * STEPS_PER_SECOND {
                crowd.draw(now);
            }
        }
        let end = EPOCH + Duration::from_secs(self.seconds + AFTERWARDS);
        crowd.report(end, &truth)
    }
}

/// Flat ground with nothing in the way, as far as one can go.
pub fn open_ground() -> World {
    World {
        notice: String::new(),
        collisions: Box::new(OpenGround),
        paths: Box::new(OpenGround),
        start: Vec3::default(),
    }
}

struct OpenGround;

impl Collisions for OpenGround {
    fn first_hit(&self, from: Vec3, to: Vec3) -> Option<Hit> {
        let down = from.z - to.z;
        let share = from.z / down;
        if !(0.0..=1.0).contains(&share) {
            return None;
        }
        let (east, north) = ((to.x - from.x) * share, (to.y - from.y) * share);
        Some(Hit {
            point: Vec3::new(from.x + east, from.y + north, 0.0),
            normal: Vec3::new(0.0, 0.0, down.signum()),
            distance: east.hypot(north).hypot(from.z),
        })
    }

    fn part(&self, _: Vec3, _: Vec3) -> Box<dyn Collisions> {
        Box::new(Self)
    }

    fn contacts(&self, _: Ball) -> Vec<Contact> {
        Vec::new()
    }
}

impl Paths for OpenGround {
    fn path(&self, from: Vec3, to: Vec3) -> Result<Vec<Vec3>, NoPath> {
        Ok(vec![from, to])
    }
}
