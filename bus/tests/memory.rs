//! The bus in memory keeps the promises, on a perfect network and on a terrible one.

#![expect(
    clippy::panic,
    clippy::unwrap_used,
    reason = "a test stops at the first surprise"
)]

mod contract;

use std::time::Duration;

use contract::{Bench, TICK, name};
use worldsim_bus::{
    Edge, Faults, MemoryNetwork, Passing, Place, Reader, WorldBus, ZoneBus, ZoneNews,
};
use worldsim_core::ZoneId;
use worldsim_world_messages::{
    Event, EventId, EventType, Filter, Position, Timestamp, WorldMessage, WorldNews,
};

const TERRIBLE: Faults = Faults {
    lost: 40,
    repeated: 30,
    longest_delay: 5,
};

struct MemoryBench {
    network: MemoryNetwork,
    now: Timestamp,
}

impl MemoryBench {
    fn new(seed: u64, faults: Faults) -> Self {
        let now = Timestamp(1_000_000);
        Self {
            network: MemoryNetwork::new(seed, faults, now),
            now,
        }
    }
}

impl Bench for MemoryBench {
    fn world(&mut self, reader: Reader, filters: &[Filter]) -> Box<dyn WorldBus> {
        Box::new(self.network.world(reader, filters))
    }

    fn zone(&mut self, place: Place) -> Box<dyn ZoneBus> {
        Box::new(self.network.zone(place))
    }

    fn inject(&mut self, subject: &str, payload: &[u8]) {
        self.network.inject(subject, payload);
    }

    fn now(&self) -> Timestamp {
        self.now
    }

    fn pass(&mut self) {
        self.now = self.now.after(TICK);
        self.network.advance(self.now);
    }

    fn long(&self) -> usize {
        200
    }
}

macro_rules! on_a_perfect_network {
    ($($promise:ident,)*) => {
        mod perfect {
            $(
                #[test]
                fn $promise() {
                    super::contract::$promise(&mut super::MemoryBench::new(1, super::Faults::NONE));
                }
            )*
        }
    };
}
contract::each_promise!(on_a_perfect_network);

macro_rules! on_a_terrible_network {
    ($($promise:ident,)*) => {
        mod terrible {
            $(
                #[test]
                fn $promise() {
                    for seed in 0..100 {
                        // The last line names the seed that fails.
                        println!("seed {seed}");
                        super::contract::$promise(&mut super::MemoryBench::new(seed, super::TERRIBLE));
                    }
                }
            )*
        }
    };
}
contract::each_promise!(on_a_terrible_network);

fn event(id: u128) -> WorldMessage {
    WorldMessage::Event(Event {
        id: EventId(id),
        event_type: EventType::new("moved").unwrap(),
        about: name("group-1"),
        position: Position::new(0.0, 0.0, 0.0).unwrap(),
        body: Vec::new(),
    })
}

/// Sends 200 numbered ghosts and 20 events, and returns everything that two readers saw, in order.
fn run(seed: u64, faults: Faults) -> (Vec<u8>, Vec<WorldNews>) {
    let mut bench = MemoryBench::new(seed, faults);
    let mut sender = bench.zone(Place::Zone(ZoneId(1)));
    let mut receiver = bench.zone(Place::Zone(ZoneId(2)));
    let mut writer = bench.world(Reader::Resume(name("writer")), &[]);
    let mut reader = bench.world(Reader::Resume(name("reader")), &[Filter::default()]);
    let (mut ghosts, mut events) = (Vec::new(), Vec::new());
    for number in 0..=u8::MAX {
        if number < 200 {
            sender
                .send(Passing::Ghosts(Edge {
                    from: ZoneId(1),
                    to: ZoneId(2),
                    payload: vec![number],
                }))
                .unwrap();
        }
        if number < 20 {
            writer.publish(&event(number.into())).unwrap();
        }
        bench.pass();
        while let Some(news) = receiver.receive() {
            if let ZoneNews::Passing(Passing::Ghosts(edge)) = news {
                ghosts.extend(edge.payload);
            }
        }
        while let Some(news) = reader.receive() {
            if let WorldNews::Message { delivery, .. } = news {
                reader.acknowledge(delivery);
            }
            events.push(news);
        }
    }
    (ghosts, events)
}

#[test]
fn same_seed_same_run() {
    assert_eq!(run(7, TERRIBLE), run(7, TERRIBLE));
    assert_ne!(run(7, TERRIBLE), run(8, TERRIBLE));
}

#[test]
fn a_perfect_network_loses_repeats_and_reorders_nothing() {
    let (ghosts, events) = run(1, Faults::NONE);
    assert_eq!(ghosts, (0..200).collect::<Vec<u8>>());
    assert_eq!(events.len(), 20);
}

#[test]
fn faults_really_happen() {
    let only = |lost, repeated, longest_delay| {
        run(
            1,
            Faults {
                lost,
                repeated,
                longest_delay,
            },
        )
        .0
    };
    let distinct = |mut ghosts: Vec<u8>| {
        ghosts.sort_unstable();
        ghosts.dedup();
        ghosts.len()
    };

    let lossy = only(40, 0, 0);
    assert!((80..160).contains(&lossy.len()), "{}", lossy.len());
    assert!(lossy.is_sorted());

    let repeating = only(0, 30, 0);
    assert!((230..290).contains(&repeating.len()), "{}", repeating.len());
    assert_eq!(distinct(repeating), 200);

    let slow = only(0, 0, 5);
    assert!(!slow.is_sorted());
    assert_eq!(distinct(slow), 200);
}

/// NATS does the same. `nats.rs` checks its setting, because waiting for it would take minutes.
#[test]
fn a_copy_that_comes_after_two_minutes_is_stored_again() {
    let mut bench = MemoryBench::new(1, Faults::NONE);
    let mut module = bench.world(Reader::Resume(name("module")), &[Filter::default()]);
    let message = event(1);
    let mut read_after = |pause: Duration| {
        bench.now = bench.now.after(pause);
        module.publish(&message).unwrap();
        let mut times = 0;
        for _ in 0..bench.long() {
            bench.pass();
            while let Some(news) = module.receive() {
                if let WorldNews::Message { delivery, .. } = news {
                    times += 1;
                    module.acknowledge(delivery);
                }
            }
        }
        times
    };
    assert_eq!(read_after(Duration::ZERO), 1);
    assert_eq!(read_after(Duration::from_secs(110)), 0);
    assert_eq!(read_after(Duration::from_secs(10)), 1);
    assert_eq!(read_after(Duration::from_secs(110)), 0);
}
