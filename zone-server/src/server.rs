//! The messages of the gateways around the simulation. No socket and no clock in here either.

use std::{collections::BTreeMap, net::SocketAddr, time::Duration};

use worldsim_core::Tick;
use worldsim_network::{ConnectionId, Datagrams, FromZone, Sequence, ToZone, ZoneEntity};

use crate::{Input, Keeper, Simulation};

/// A gateway that has not asked for this long gets no more states.
const FORGOTTEN_AFTER: Duration = Duration::from_secs(3);
/// The most gateways that are served at once.
const MOST_GATEWAYS: usize = 64;
/// The most inputs kept for one tick: a flood cannot take all the memory.
const MOST_INPUTS: usize = 100_000;

pub struct Server {
    simulation: Simulation,
    /// When each one last asked.
    gateways: BTreeMap<SocketAddr, Duration>,
    inputs: Vec<Input>,
    keeper: Option<Keeper>,
}

impl Server {
    /// Forgets everything when it stops, for a bench or a test.
    pub fn new(simulation: Simulation) -> Self {
        Self {
            simulation,
            gateways: BTreeMap::new(),
            inputs: Vec::new(),
            keeper: None,
        }
    }

    /// Runs only while it has the zone, and keeps the entities in the snapshot store.
    pub fn kept(simulation: Simulation, keeper: Keeper) -> Self {
        Self {
            keeper: Some(keeper),
            ..Self::new(simulation)
        }
    }

    /// Whether this server simulates the zone, instead of waiting for it.
    pub fn runs(&self) -> bool {
        self.keeper.as_ref().is_none_or(Keeper::runs)
    }

    pub fn simulation(&self) -> &Simulation {
        &self.simulation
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
            }) => {
                if self.inputs.len() < MOST_INPUTS {
                    self.inputs.push(Input {
                        entity,
                        connection,
                        sequence,
                        seen,
                        wish,
                    });
                }
            }
            // Whatever is not a message is lost on the way.
            Err(_) => {}
        }
    }

    /// Runs one tick with what has arrived, if this server has the zone, and sends the states to every gateway that listens.
    pub fn tick(&mut self, now: Duration, tick: Tick, network: &mut impl Datagrams) {
        self.gateways
            .retain(|_, asked| now.saturating_sub(*asked) < FORGOTTEN_AFTER);
        if let Some(keeper) = &mut self.keeper
            && !keeper.before(now, tick, &mut self.simulation, &mut self.inputs)
        {
            return;
        }
        self.simulation.step(tick, &self.inputs);
        self.inputs.clear();
        if let Some(keeper) = &mut self.keeper {
            keeper.after(now, &mut self.simulation);
        }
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
                    controlled: Some((ConnectionId(walker.connection), Sequence(walker.sequence))),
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
