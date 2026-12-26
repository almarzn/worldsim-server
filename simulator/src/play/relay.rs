//! Between the page and the client: wishes and motions one way, states the other.

use std::{collections::VecDeque, net::SocketAddr, time::Duration};

use serde::{Deserialize, Serialize};
use worldsim_core::{EntityId, Lean, Motion, StanceId, Tick, Vec3, Wish};
use worldsim_network::{Client, Connection, Datagrams, FromClient, Refusal, Sequence, Sighting};

/// A wish or a motion that the page does not repeat within this time is over. A page that freezes stops its player
/// and its ride.
const WISH_LASTS: Duration = Duration::from_millis(600);
/// The page hears something at least this often, even with no state.
const SPEAK_EVERY: Duration = Duration::from_millis(100);
/// Inputs sent whose answer is still awaited, at most: 5 s of them.
const AWAITED: usize = 100;
/// How high above the ground the page aims: the chest of whoever stands there.
const CHEST_M: f32 = 1.2;
/// The zone takes a ride up to 1 m under the ground.
const UNDER_M: f32 = 0.3;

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
    /// Get into a ride, or out with `null`.
    Board {
        // Read this way, the field must be there: any message would else be one to get out.
        #[serde(deserialize_with = "Option::deserialize")]
        board: Option<u64>,
    },
    /// Where the page has driven the ride.
    Drive { drive: Drive },
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Drive {
    /// The one that the page was told last.
    pub placed: u64,
    pub x: f32,
    pub y: f32,
    pub east: f32,
    pub north: f32,
    pub heading: f32,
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
    /// Every motion of the page repeats it. `null` when the player drives nothing, or while the state of the ride is
    /// older than the last decision of the zone about its place.
    pub placed: Option<u64>,
    /// `[id, x, y, east velocity, north velocity, heading]` of what the player drives, `null` with `placed`.
    pub ride: Option<Driven>,
    /// `[x, y, east velocity, north velocity, heading, kind, stance, health, aboard]`. `aboard` is the ID of the ride
    /// that the entity is in, or 0.
    pub own: Option<Own>,
    /// `[entity, tick, x, y, east velocity, north velocity, heading, kind, stance, health, aboard]`.
    pub others: Vec<Other>,
}

pub type Own = (f32, f32, f32, f32, f32, u16, u16, u8, u64);
pub type Other = (u64, u64, f32, f32, f32, f32, f32, u16, u16, u8, u64);
pub type Driven = (u64, f32, f32, f32, f32, f32);

#[derive(Debug)]
pub struct Relay {
    client: Client,
    wished: Option<Duration>,
    /// When the last motion of the page came.
    drove: Option<Duration>,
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
            drove: None,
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
            FromPage::Board { board } => self.client.board(board.map(EntityId)),
            FromPage::Drive { drive } => self.drive(now, drive),
        }
    }

    fn shoot(&mut self, east: f32, north: f32, at: f64) {
        if !(east.is_finite() && north.is_finite() && at.is_finite()) {
            return;
        }
        let Some(own) = self.client.view().own() else {
            return;
        };
        let point = Vec3::new(east, north, own.state.position.z + CHEST_M);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the cast saturates"
        )]
        let seen = Tick(at.round() as u64);
        self.client.shoot(seen, point);
    }

    /// The page knows nothing of heights: the ride is a little under the last one that it was seen at, and the zone lifts
    /// it onto the ground.
    fn drive(&mut self, now: Duration, drive: Drive) {
        let Some(driving) = self.client.view().driving() else {
            return;
        };
        let state = driving.ride.state;
        let motion = Motion::new(
            Tick(drive.placed),
            Vec3::new(drive.x, drive.y, state.position.z - UNDER_M),
            Vec3::new(drive.east, drive.north, state.velocity.z),
            drive.heading,
            Lean::default(),
        );
        if let Some(motion) = motion {
            self.drove = Some(now);
            self.client.drive(motion);
        }
    }

    /// Stops the player and its ride, when nobody looks at them any more. It keeps its stance, and stays aboard.
    pub fn stay(&mut self) {
        self.stop_walking();
        self.stop_driving();
    }

    fn stop_walking(&mut self) {
        self.wished = None;
        self.client.wish(Wish::STAY.with_stance(self.stance));
    }

    /// Leaves the ride at the last place that the page drove it to. It says nothing of a speed of 0: a page that was only
    /// late goes on as fast as before.
    fn stop_driving(&mut self) {
        self.drove = None;
        self.client.let_go();
    }

    /// Call often. Returns what the page must be told now.
    pub fn update(&mut self, now: Duration, net: &mut impl Datagrams) -> Option<ToPage> {
        if self.wished.is_some_and(|wished| now > wished + WISH_LASTS) {
            self.stop_walking();
        }
        if self.drove.is_some_and(|at| now > at + WISH_LASTS) {
            self.stop_driving();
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
        let driving = view.driving();
        Some(ToPage {
            link,
            tick: view.tick().0,
            silent: milliseconds(now.saturating_sub(self.newest.1)),
            age: self
                .applied
                .map(|(sent, _)| milliseconds(now.saturating_sub(sent.left))),
            delay: self.applied.map(|(_, delay)| milliseconds(delay)),
            choice: self.applied.map(|(sent, _)| sent.choice),
            placed: driving.map(|driving| driving.placed.0),
            ride: driving.map(|driving| driven(driving.ride)),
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
        state.aboard.map_or(0, |ride| ride.0),
    )
}

fn driven(Sighting { state, .. }: &Sighting) -> Driven {
    let (position, velocity) = (state.position, state.velocity);
    (
        state.id.0,
        position.x,
        position.y,
        velocity.x,
        velocity.y,
        state.heading,
    )
}

fn other(sighting: &Sighting) -> Other {
    let (x, y, east, north, heading, kind, stance, health, aboard) = own(sighting);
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
        aboard,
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
