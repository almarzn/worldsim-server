//! The bots of one thread.

use std::{net::SocketAddr, time::Duration};

use worldsim_core::{EntityId, Tick};
use worldsim_network::{Client, Connection, Datagrams};

use crate::bots::{Figures, Walker};

/// Which bots, and how they behave.
#[derive(Clone, Debug)]
pub struct Settings {
    pub gateways: Vec<SocketAddr>,
    /// The entity of bot `n` is `first_entity + n`.
    pub first_entity: u64,
    pub seed: u64,
    /// How far a bot goes from where it appeared, in meters.
    pub radius: f32,
    /// How many bots start in each second.
    pub per_second: u32,
}

/// Many clients, each with its own socket, on one thread. Nothing here reads a clock.
pub struct Swarm<D> {
    bots: Vec<Bot<D>>,
    window_start: Duration,
    window: Figures,
    updated: Option<Duration>,
}

struct Bot<D> {
    client: Client,
    walker: Walker,
    net: Counted<D>,
    starts: Duration,
    connected: bool,
    has_connected: bool,
    /// The newest tick seen, and when. `None` until the first one of this session.
    state: Option<(Tick, Duration)>,
}

struct Counted<D> {
    net: D,
    received: u64,
    sent: u64,
}

impl<D: Datagrams> Datagrams for Counted<D> {
    fn send(&mut self, to: SocketAddr, payload: &[u8]) {
        self.sent += payload.len() as u64;
        self.net.send(to, payload);
    }

    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        let datagram = self.net.receive()?;
        self.received += datagram.1.len() as u64;
        Some(datagram)
    }
}

impl<D: Datagrams> Swarm<D> {
    /// The bots `numbers`, each on the socket that `socket` gives for its number.
    pub fn new<E>(
        settings: &Settings,
        numbers: impl IntoIterator<Item = u32>,
        mut socket: impl FnMut(u32) -> Result<D, E>,
    ) -> Result<Self, E> {
        let bots = numbers
            .into_iter()
            .map(|number| {
                let entity = EntityId(settings.first_entity + u64::from(number));
                let seed = settings.seed.wrapping_add(u64::from(number) << 20);
                Ok(Bot {
                    client: Client::new(entity, settings.gateways.clone(), seed),
                    walker: Walker::new(!seed, settings.radius),
                    net: Counted {
                        net: socket(number)?,
                        received: 0,
                        sent: 0,
                    },
                    starts: Duration::from_secs(1) * number / settings.per_second.max(1),
                    connected: false,
                    has_connected: false,
                    state: None,
                })
            })
            .collect::<Result<_, E>>()?;
        Ok(Self {
            bots,
            window_start: Duration::ZERO,
            window: Figures::default(),
            updated: None,
        })
    }

    /// Call often, at least every few tens of milliseconds, with a time that never goes back.
    pub fn update(&mut self, now: Duration) {
        if let Some(before) = self.updated.replace(now) {
            self.window.slowest_round = self.window.slowest_round.max(now.saturating_sub(before));
        }
        for bot in &mut self.bots {
            if now < bot.starts {
                continue;
            }
            let position = bot
                .client
                .view()
                .own()
                .map(|own| (own.state.position.x, own.state.position.y));
            let wish = bot.walker.wish(now, position);
            bot.client.wish(wish);
            bot.client.update(now, &mut bot.net);
            let view = bot.client.view();
            let connected = view.connection() == Connection::Connected;
            if connected && !bot.has_connected {
                bot.has_connected = true;
                self.window
                    .time_to_connect
                    .push(now.saturating_sub(bot.starts));
            }
            if bot.connected && !connected {
                self.window.lost += 1;
                bot.state = None;
            }
            bot.connected = connected;
            if connected {
                match bot.state {
                    Some((tick, since)) => {
                        self.window.longest_gap =
                            self.window.longest_gap.max(now.saturating_sub(since));
                        if view.tick() > tick {
                            self.window.states += 1;
                            bot.state = Some((view.tick(), now));
                        }
                    }
                    // The wait for the first state counts as a gap too.
                    None => bot.state = Some((view.tick(), now)),
                }
            }
        }
    }

    /// The figures since the last call, or since time zero. Times to connect are of all bots so far.
    pub fn figures(&mut self, now: Duration) -> Figures {
        let mut figures = self.window.clone();
        figures.window = now.saturating_sub(self.window_start);
        figures.bots = self.bots.len();
        for bot in &mut self.bots {
            if bot.connected {
                figures.connected += 1;
                figures.in_sight += bot.client.view().others().count();
            }
            figures.received += std::mem::take(&mut bot.net.received);
            figures.sent += std::mem::take(&mut bot.net.sent);
        }
        self.window_start = now;
        self.window.states = 0;
        self.window.lost = 0;
        self.window.longest_gap = Duration::ZERO;
        self.window.slowest_round = Duration::ZERO;
        figures
    }

    /// Tells the gateway that they leave.
    pub fn leave(self) {
        for mut bot in self.bots {
            bot.client.leave(&mut bot.net);
        }
    }
}
