//! The messages of the gateways around the simulation. No socket and no clock in here either.

use std::{collections::BTreeMap, net::SocketAddr, time::Duration};

use worldsim_core::Tick;
use worldsim_network::{
    ConnectionId, Controlled, Datagrams, FromZone, Sequence, ToZone, ZoneEntity,
};

use crate::{Input, Kernel, Simulation};

/// A gateway that has not asked for this long gets no more states.
const FORGOTTEN_AFTER: Duration = Duration::from_secs(3);
/// The most gateways that are served at once.
const MOST_GATEWAYS: usize = 64;
/// The most inputs kept for one tick: a flood cannot take all the memory.
const MOST_INPUTS: usize = 100_000;

pub struct Server<K = Simulation> {
    simulation: K,
    /// When each one last asked.
    gateways: BTreeMap<SocketAddr, Duration>,
    inputs: Vec<Input>,
}

impl<K: Kernel> Server<K> {
    pub fn new(simulation: K) -> Self {
        Self {
            simulation,
            gateways: BTreeMap::new(),
            inputs: Vec::new(),
        }
    }

    pub fn simulation(&self) -> &K {
        &self.simulation
    }

    /// For what acts on the characters between two ticks.
    pub fn simulation_mut(&mut self) -> &mut K {
        &mut self.simulation
    }

    /// For what decides which players are here, with the inputs of the next tick.
    pub fn parts_mut(&mut self) -> (&mut K, &mut Vec<Input>) {
        (&mut self.simulation, &mut self.inputs)
    }

    /// Takes a datagram from the network. `now` is the time since any fixed instant.
    pub fn receive(&mut self, now: Duration, from: SocketAddr, payload: &[u8]) {
        match ToZone::decode(payload) {
            Ok(ToZone::Listen) => {
                if self.gateways.len() < MOST_GATEWAYS || self.gateways.contains_key(&from) {
                    self.gateways.insert(from, now);
                }
            }
            Ok(ToZone::Input {
                entity,
                connection: ConnectionId(connection),
                sequence: Sequence(sequence),
                seen,
                wish,
                shots,
                board,
                motion,
            }) => {
                if self.inputs.len() < MOST_INPUTS {
                    self.inputs.push(Input {
                        entity,
                        connection,
                        sequence,
                        seen,
                        wish,
                        shots,
                        board,
                        motion,
                    });
                }
            }
            // Whatever is not a message is lost on the way.
            Err(_) => {}
        }
    }

    /// Runs one tick with what has arrived, and sends the states to every gateway that listens.
    pub fn tick(&mut self, now: Duration, tick: Tick, network: &mut impl Datagrams) {
        self.gateways
            .retain(|_, asked| now.saturating_sub(*asked) < FORGOTTEN_AFTER);
        self.simulation.step(tick, &self.inputs);
        self.inputs.clear();
        if self.gateways.is_empty() {
            return;
        }
        // Even with nobody, so that a new client learns the tick and its first input counts.
        let states = FromZone::States {
            tick: self.simulation.tick(),
            states: self
                .simulation
                .walkers()
                .map(|walker| ZoneEntity {
                    state: walker.state,
                    controlled: walker.controlled.map(|by| Controlled {
                        connection: ConnectionId(by.connection),
                        sequence: Sequence(by.sequence),
                        shot: by.shot,
                        placed: by.placed,
                    }),
                })
                .collect(),
        };
        for datagram in states.encode() {
            for &gateway in self.gateways.keys() {
                network.send(gateway, &datagram);
            }
        }
    }
}
