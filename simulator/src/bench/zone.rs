use std::{collections::BTreeMap, net::SocketAddr, time::Duration};

use worldsim_core::{EntityId, EntityState, TICKS_PER_SECOND, Tick};
use worldsim_network::{ConnectionId, Datagrams, Sequence, ToZone};
use worldsim_zone_server::{Figures, Report, Server, Simulation};

use crate::bench::{Recording, recording::Playback};

/// What a zone did with a recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Replayed {
    /// How long the ticks took.
    pub times: Report,
    pub most_entities: usize,
    /// Of every position at every tick. An optimization that changes nothing gives the same one.
    pub fingerprint: u64,
}

/// What leaves goes nowhere.
struct Wire;

impl Datagrams for Wire {
    fn send(&mut self, _: SocketAddr, _: &[u8]) {}

    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        None
    }
}

/// Plays `recording` to `simulation`, which starts at tick 0, tick after tick without a pause, and times each tick with `clock`. There is no
/// network, so what is measured is the work of the zone alone: to move everyone, and to encode the states once.
///
/// `None` if the recording is empty.
pub fn replay_zone(
    recording: &Recording,
    simulation: Simulation,
    mut clock: impl FnMut() -> Duration,
) -> Option<Replayed> {
    let gateway = SocketAddr::from(([127, 0, 0, 1], 1));
    let period = Duration::from_secs(1) / u32::try_from(TICKS_PER_SECOND).ok()?;
    let mut server = Server::new(simulation);
    let mut playback = Playback::new(recording);
    let mut sequences: BTreeMap<u32, u32> = BTreeMap::new();
    let mut figures = Figures::default();
    let mut most_entities = 0;
    let mut fingerprint = Fingerprint::new();
    let mut now = Duration::ZERO;
    let mut tick = Tick(0);
    while now < recording.duration() {
        now += period;
        tick.0 += 1;
        playback.advance(now);
        server.receive(now, gateway, &ToZone::Listen.encode());
        for (&player, &wish) in playback.present() {
            let sequence = sequences.entry(player).or_default();
            *sequence += 1;
            let input = ToZone::Input {
                entity: EntityId(u64::from(player)),
                connection: ConnectionId(1),
                sequence: Sequence(*sequence),
                seen: tick,
                wish,
            };
            server.receive(now, gateway, &input.encode());
        }
        let before = clock();
        server.tick(now, tick, &mut Wire);
        figures.add(clock().saturating_sub(before));
        most_entities = most_entities.max(server.simulation().walkers().len());
        for walker in server.simulation().walkers() {
            fingerprint.add_place(&walker.state);
        }
    }
    Some(Replayed {
        times: figures.take()?,
        most_entities,
        fingerprint: fingerprint.value(),
    })
}

/// FNV-1a.
pub(crate) struct Fingerprint(u64);

impl Fingerprint {
    pub(crate) fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    pub(crate) fn value(&self) -> u64 {
        self.0
    }

    pub(crate) fn add_place(&mut self, state: &EntityState) {
        self.add(state.id.0);
        self.add(u64::from(state.position.x.to_bits()));
        self.add(u64::from(state.position.y.to_bits()));
    }

    pub(crate) fn add(&mut self, value: u64) {
        for byte in value.to_le_bytes() {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}
