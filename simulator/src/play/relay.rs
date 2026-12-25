//! Between the page and the client: wishes one way, states the other.

use std::{collections::VecDeque, net::SocketAddr, time::Duration};

use serde::{Deserialize, Serialize};
use worldsim_core::{EntityId, StanceId, Tick, Vec3, Wish};
use worldsim_network::{Client, Connection, Datagrams, FromClient, Refusal, Sequence, Sighting};

/// A wish that the page does not repeat within this time is over. A page that freezes stops its player.
const WISH_LASTS: Duration = Duration::from_millis(600);
/// The page hears something at least this often, even with no state.
const SPEAK_EVERY: Duration = Duration::from_millis(100);
/// Inputs sent whose answer is still awaited, at most: 5 s of them.
const AWAITED: usize = 100;
/// How high above the ground the page aims: the eyes of the zone server.
const EYES_M: f32 = 1.2;

/// A message of the page.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum FromPage {
    Wish {
        east: f32,
        north: f32,
        /// Absent is the usual one.
        #[serde(default)]
        stance: u16,
        /// Which choice of the page the stance is. The page makes up the number.
        #[serde(default)]
        choice: u32,
    },
    /// Fire toward a point in meters, at the picture of the tick `at`: the page draws between two ticks.
    Shoot { shoot: (f32, f32), at: f64 },
    /// Take the player back from the device that took it.
    TakeBack { take_back: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Link {
    Connecting,
    Connected,
    /// Another device controls the player.
    Replaced,
    /// The gateway speaks another version.
    Version,
    /// Every gateway is full.
    Full,
}

/// What the page is told. Positions are in meters, times in milliseconds.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ToPage {
    pub link: Link,
    /// The newest tick heard of.
    pub tick: u64,
    /// Since that tick came. Large when the gateway lives and the zone does not.
    pub silent: u64,
    /// Since the newest input that the zone has applied left. What the player did since then is not in `own` yet.
    pub age: Option<u64>,
    /// From an input to the first state that answers it.
    pub delay: Option<u64>,
    /// The choice in that input: `own` holds its outcome.
    pub choice: Option<u32>,
    /// `[x, y, east velocity, north velocity, heading, kind, stance, health]`.
    pub own: Option<Own>,
    /// `[entity, tick, x, y, east velocity, north velocity, heading, kind, stance, health]`.
    pub others: Vec<Other>,
}

pub type Own = (f32, f32, f32, f32, f32, u16, u16, u8);
pub type Other = (u64, u64, f32, f32, f32, f32, f32, u16, u16, u8);

#[derive(Debug)]
pub struct Relay {
    client: Client,
    wished: Option<Duration>,
    /// It holds until the page says otherwise, even when the walk is over.
    stance: StanceId,
    choice: u32,
    /// The inputs that left, oldest first.
    sent: VecDeque<Sent>,
    /// The newest applied input, and how long its answer took.
    applied: Option<(Sent, Duration)>,
    newest: (Tick, Duration),
    spoke: Option<(Link, Tick, Duration)>,
}

#[derive(Clone, Copy, Debug)]
struct Sent {
    sequence: Sequence,
    left: Duration,
    choice: u32,
}

impl Relay {
    pub fn new(entity: EntityId, gateways: Vec<SocketAddr>, seed: u64) -> Self {
        Self {
            client: Client::new(entity, gateways, seed),
            wished: None,
            stance: StanceId::default(),
            choice: 0,
            sent: VecDeque::new(),
            applied: None,
            newest: (Tick(0), Duration::ZERO),
            spoke: None,
        }
    }

    pub fn hear(&mut self, now: Duration, message: FromPage) {
        match message {
            FromPage::Wish {
                east,
                north,
                stance,
                choice,
            } => {
                if let Some(wish) = Wish::new(east, north) {
                    self.wished = Some(now);
                    self.stance = StanceId(stance);
                    self.choice = choice;
                    self.client.wish(wish.with_stance(self.stance));
                }
            }
            FromPage::Shoot {
                shoot: (east, north),
                at,
            } => self.shoot(east, north, at),
            FromPage::TakeBack { take_back } => {
                if take_back {
                    self.client.take_back();
                }
            }
        }
    }

    fn shoot(&mut self, east: f32, north: f32, at: f64) {
        if !(east.is_finite() && north.is_finite() && at.is_finite()) {
            return;
        }
        let Some(own) = self.client.view().own() else {
            return;
        };
        let point = Vec3::new(east, north, own.state.position.z + EYES_M);
        // A tick before the first one counts as the first one. The client refuses one that it has not heard of.
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the cast saturates"
        )]
        let seen = Tick(at.round() as u64);
        self.client.shoot(seen, point);
    }

    /// Stops the player, when nobody looks at it any more. It keeps its stance.
    pub fn stay(&mut self) {
        self.wished = None;
        self.client.wish(Wish::STAY.with_stance(self.stance));
    }

    /// Call often. Returns what the page must be told now.
    pub fn update(&mut self, now: Duration, net: &mut impl Datagrams) -> Option<ToPage> {
        if self.wished.is_some_and(|wished| now > wished + WISH_LASTS) {
            self.stay();
        }
        let mut tap = Tap {
            net,
            now,
            choice: self.choice,
            sent: &mut self.sent,
        };
        self.client.update(now, &mut tap);
        let view = self.client.view();
        if let Some(applied) = view.applied() {
            while let Some(&sent) = self.sent.front() {
                if sent.sequence > applied {
                    break;
                }
                self.sent.pop_front();
                if sent.sequence == applied {
                    self.applied = Some((sent, now.saturating_sub(sent.left)));
                }
            }
        }
        if view.tick() > self.newest.0 {
            self.newest = (view.tick(), now);
        }
        let link = match view.connection() {
            Connection::Connecting => Link::Connecting,
            Connection::Connected => Link::Connected,
            Connection::Replaced => Link::Replaced,
            Connection::Refused(Refusal::Version) => Link::Version,
            Connection::Refused(Refusal::Full) => Link::Full,
        };
        let due = self.spoke.is_none_or(|(spoken, tick, at)| {
            spoken != link || tick != view.tick() || now >= at + SPEAK_EVERY
        });
        if !due {
            return None;
        }
        self.spoke = Some((link, view.tick(), now));
        let milliseconds = |time: Duration| u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
        Some(ToPage {
            link,
            tick: view.tick().0,
            silent: milliseconds(now.saturating_sub(self.newest.1)),
            age: self
                .applied
                .map(|(sent, _)| milliseconds(now.saturating_sub(sent.left))),
            delay: self.applied.map(|(_, delay)| milliseconds(delay)),
            choice: self.applied.map(|(sent, _)| sent.choice),
            own: view.own().map(own),
            others: view.others().map(other).collect(),
        })
    }

    pub fn leave(self, net: &mut impl Datagrams) {
        self.client.leave(net);
    }
}

fn own(Sighting { state, .. }: &Sighting) -> Own {
    let (position, velocity) = (state.position, state.velocity);
    (
        position.x,
        position.y,
        velocity.x,
        velocity.y,
        state.heading,
        state.kind.0,
        state.stance.0,
        state.health.percent(),
    )
}

fn other(sighting: &Sighting) -> Other {
    let (x, y, east, north, heading, kind, stance, health) = own(sighting);
    (
        sighting.state.id.0,
        sighting.tick.0,
        x,
        y,
        east,
        north,
        heading,
        kind,
        stance,
        health,
    )
}

/// Notes when each input leaves.
struct Tap<'a, D> {
    net: &'a mut D,
    now: Duration,
    choice: u32,
    sent: &'a mut VecDeque<Sent>,
}

impl<D: Datagrams> Datagrams for Tap<'_, D> {
    fn send(&mut self, to: SocketAddr, payload: &[u8]) {
        if let Ok(FromClient::Input { sequence, .. }) = FromClient::decode(payload) {
            if self.sent.len() == AWAITED {
                self.sent.pop_front();
            }
            self.sent.push_back(Sent {
                sequence,
                left: self.now,
                choice: self.choice,
            });
        }
        self.net.send(to, payload);
    }

    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        self.net.receive()
    }
}
