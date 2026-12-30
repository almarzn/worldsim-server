//! The player's side: a state machine without sockets or clock. It is the client of `proofs/gateway`.

use std::{collections::BTreeMap, net::SocketAddr, time::Duration};

use worldsim_core::{
    Board, EntityId, EntityState, Motion, Shot, ShotNumber, Shots, TICKS_PER_SECOND, Tick, Vec3,
    Wish,
};

use crate::{Datagrams, FromClient, Refusal, Sequence, Session, ToClient, VERSION, random::Random};

/// Between two inputs.
const INPUT_EVERY: Duration = Duration::from_millis(1000 / TICKS_PER_SECOND);
/// Between two hellos without an answer. Both steps of the handshake have ten tries before [`SILENCE`] ends.
const HELLO_EVERY: Duration = Duration::from_millis(100);
/// A client that hears nothing at all for this long takes another gateway.
const SILENCE: Duration = Duration::from_secs(1);
/// An entity leaves the view when the world went on without it for this many ticks: 500 ms.
const FORGET_AFTER: u64 = TICKS_PER_SECOND / 2;
/// When the newest tick goes up by more than this at once, the world had stopped in between: a new zone server starts at
/// a much later tick than the dead one. It then counts as this many, so that the entities have the time to come back
/// one after the other.
const LONGEST_STEP: u64 = 5;
/// A state this many ticks behind the newest one is not shown. It bounds what the client remembers.
const TOO_OLD: u64 = TICKS_PER_SECOND;
/// The most datagrams that one update reads, so that a flood cannot hold it.
const MOST_PER_UPDATE: usize = 1024;

/// Where the client stands with a gateway.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Connection {
    #[default]
    Connecting,
    Connected,
    /// Another connection controls the entity. The client says nothing until [`Client::take_back`].
    Replaced,
    /// The last answer to a hello. The client keeps trying.
    Refused(Refusal),
}

/// An entity as the newest state of it says.
#[derive(Clone, Copy, Debug)]
pub struct Sighting {
    pub state: EntityState,
    pub tick: Tick,
    /// [`View::age`] when the client heard of it.
    heard: u64,
}

/// The ride that this client is at the wheel of.
#[derive(Clone, Copy, Debug)]
pub struct Driving<'a> {
    pub ride: &'a Sighting,
    /// Every motion repeats it.
    pub placed: Tick,
}

/// What the player sees. The state of an entity never goes back in time. When the world stops, because its zone server
/// died for example, the view stays as it is.
#[derive(Debug)]
pub struct View {
    own: EntityId,
    connection: Connection,
    tick: Tick,
    /// For how many ticks the world went on in front of this client. It stands still when the world does.
    age: u64,
    applied: Option<Sequence>,
    shot: ShotNumber,
    /// As the newest state of the player's entity said.
    placed: Option<Tick>,
    entities: BTreeMap<EntityId, Sighting>,
}

impl View {
    pub fn connection(&self) -> Connection {
        self.connection
    }

    /// The newest tick heard of.
    pub fn tick(&self) -> Tick {
        self.tick
    }

    /// The newest input of this client that a zone says it has applied.
    pub fn applied(&self) -> Option<Sequence> {
        self.applied
    }

    /// The last shot of the player's entity that a zone says it has answered. It may be one of another device.
    pub fn shot(&self) -> ShotNumber {
        self.shot
    }

    /// What the player drives. `None` until the state of the ride is at least as new as the last decision of the zone
    /// about its place: a motion never starts again from a state older than a correction.
    pub fn driving(&self) -> Option<Driving<'_>> {
        let placed = self.placed?;
        let ride = self.entities.get(&self.own()?.state.aboard?)?;
        (ride.tick >= placed).then_some(Driving { ride, placed })
    }

    /// The player's own entity, if the world has it.
    pub fn own(&self) -> Option<&Sighting> {
        self.entities.get(&self.own)
    }

    /// The other entities, by their ID.
    pub fn others(&self) -> impl Iterator<Item = &Sighting> {
        self.entities
            .values()
            .filter(|sighting| sighting.state.id != self.own)
    }
}

/// Toward the current gateway.
#[derive(Debug)]
enum Link {
    Greeting {
        nonce: u64,
        cookie: Option<u64>,
        next_hello: Duration,
    },
    Connected {
        session: Session,
        next_input: Duration,
        /// Whether a state of the player's entity came since. Until then, the view is from before: another device may
        /// have fired in between.
        fresh: bool,
    },
    /// Nothing to say, and nothing to wait for.
    Replaced,
}

#[derive(Debug)]
pub struct Client {
    gateways: Vec<SocketAddr>,
    /// The index of the current one in `gateways`.
    current: usize,
    random: Random,
    link: Link,
    wish: Wish,
    /// `None` while this device has no say in it: the entity stays in the ride that it is in, or out of one.
    board: Option<Board>,
    motion: Option<Motion>,
    /// Those without an answer.
    shots: Shots,
    /// The highest number that this client gave to a shot.
    last_shot: ShotNumber,
    /// Of the last input. It goes on from one session to the next.
    sequence: Sequence,
    /// When the current gateway was last heard, or taken. `None` before the first update.
    heard: Option<Duration>,
    view: View,
    /// The entities that left the view, with the tick they were last shown at. Kept while an older state of them
    /// could still be taken for new.
    left: BTreeMap<EntityId, Tick>,
}

impl Client {
    /// Starts with the first of `gateways`. With none, it stays connecting. `seed` sets the nonces.
    pub fn new(entity: EntityId, gateways: Vec<SocketAddr>, seed: u64) -> Self {
        let mut random = Random(seed);
        Self {
            gateways,
            current: 0,
            link: greeting(&mut random, Duration::ZERO),
            random,
            wish: Wish::STAY,
            board: None,
            motion: None,
            shots: Shots::NONE,
            last_shot: ShotNumber::default(),
            sequence: Sequence(0),
            heard: None,
            view: View {
                own: entity,
                connection: Connection::Connecting,
                tick: Tick(0),
                age: 0,
                applied: None,
                shot: ShotNumber::default(),
                placed: None,
                entities: BTreeMap::new(),
            },
            left: BTreeMap::new(),
        }
    }

    /// Where the player wants to go from now on.
    pub fn wish(&mut self, wish: Wish) {
        self.wish = wish;
    }

    /// The ride that the player wants to be in from now on. `None` gets out, once the ride is slow enough.
    ///
    /// Until the first call, and after [`Self::take_back`], a player that is found aboard stays there.
    pub fn board(&mut self, ride: Option<EntityId>) {
        self.board = Some(ride.map_or(Board::OnFoot, Board::In));
    }

    /// Where the player has driven its ride. Every input repeats it, as long as its `placed` is that of
    /// [`View::driving`].
    pub fn drive(&mut self, motion: Motion) {
        self.motion = Some(motion);
    }

    /// Says no more where the ride is. The zone stops it there if that lasts.
    pub fn let_go(&mut self) {
        self.motion = None;
    }

    /// Fires once toward the point `at`, as the player saw the world at the tick `seen`. Every input repeats the shot
    /// until a state answers it. `None` if the player's entity is not in view or not under control, if no state of it
    /// came since the connection, or if [`Shots::MOST`] shots wait already.
    pub fn shoot(&mut self, seen: Tick, at: Vec3) -> Option<ShotNumber> {
        if !matches!(self.link, Link::Connected { fresh: true, .. }) {
            return None;
        }
        // Its state also says which numbers are taken, by this device or by another one.
        self.view.own()?;
        let number = ShotNumber(self.last_shot.max(self.view.shot).0.checked_add(1)?);
        let shot = Shot {
            number,
            seen: seen.min(self.view.tick),
            at,
        };
        self.shots = Shots::new(self.shots.as_slice().iter().copied().chain([shot]))?;
        self.last_shot = number;
        Some(number)
    }

    /// The last input sent. [`View::applied`] says later which ones a zone has applied.
    pub fn sent(&self) -> Sequence {
        self.sequence
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    /// The gateway in use.
    pub fn gateway(&self) -> Option<SocketAddr> {
        self.gateways.get(self.current).copied()
    }

    /// Call often, with a time that never goes back. It reads what came, says hello, sends input 20 times per second,
    /// and takes another gateway when it has heard nothing at all for 1 s. A replaced client does none of this.
    pub fn update(&mut self, now: Duration, net: &mut impl Datagrams) {
        let Some(mut gateway) = self.gateway() else {
            return;
        };
        self.heard.get_or_insert(now);
        for _ in 0..MOST_PER_UPDATE {
            let Some((from, bytes)) = net.receive() else {
                break;
            };
            if from == gateway
                && let Ok(message) = ToClient::decode(&bytes)
            {
                self.hear(now, message);
            }
        }
        if !matches!(self.link, Link::Replaced)
            && self.heard.is_some_and(|heard| now >= heard + SILENCE)
        {
            self.current = (self.current + 1) % self.gateways.len();
            gateway = self.gateways[self.current];
            self.heard = Some(now);
            self.greet(now);
        }
        self.speak(now, gateway, net);
        self.expire();
    }

    /// Takes control of a replaced entity again: the next update says hello. It does nothing to a client that was not
    /// replaced.
    pub fn take_back(&mut self) {
        if matches!(self.link, Link::Replaced) {
            self.link = greeting(&mut self.random, Duration::ZERO);
            self.view.connection = Connection::Connecting;
            self.board = None;
            // The silence counts from the next update.
            self.heard = None;
        }
    }

    /// Tells the gateway that the player is leaving. It may not arrive; the gateway then forgets the client by itself.
    pub fn leave(self, net: &mut impl Datagrams) {
        if let (Some(gateway), Link::Connected { session, .. }) = (self.gateway(), &self.link) {
            net.send(gateway, &FromClient::Bye { session: *session }.encode());
        }
    }

    fn greet(&mut self, now: Duration) {
        self.link = greeting(&mut self.random, now);
        if self.view.connection == Connection::Connected {
            self.view.connection = Connection::Connecting;
        }
    }

    /// A datagram from the current gateway. An answer to anything but the current hello or session changes nothing.
    fn hear(&mut self, now: Duration, message: ToClient) {
        match (&mut self.link, message) {
            (
                Link::Greeting {
                    nonce,
                    cookie,
                    next_hello,
                },
                ToClient::Challenge {
                    nonce: answered,
                    cookie: given,
                },
            ) if answered == *nonce => {
                if *cookie != Some(given) {
                    *cookie = Some(given);
                    *next_hello = now;
                }
            }
            (
                Link::Greeting { nonce, .. },
                ToClient::Welcome {
                    nonce: answered,
                    session,
                },
            ) if answered == *nonce => {
                self.link = Link::Connected {
                    session,
                    next_input: now,
                    fresh: false,
                };
                self.view.connection = Connection::Connected;
            }
            (
                Link::Greeting { nonce, .. },
                ToClient::Refused {
                    nonce: answered,
                    reason,
                },
            ) if answered == *nonce => {
                self.view.connection = Connection::Refused(reason);
                // Not a sign to stay: another gateway may have room.
                return;
            }
            (
                Link::Connected { fresh, .. },
                ToClient::State {
                    tick,
                    applied,
                    shot,
                    placed,
                    entities,
                },
            ) => {
                *fresh |= entities.iter().any(|state| state.id == self.view.own);
                self.view.shot = self.view.shot.max(shot);
                self.forget_shots(self.view.shot);
                let aboard = |view: &View| view.own().and_then(|own| own.state.aboard);
                let before = aboard(&self.view);
                self.show(tick, applied, placed, entities);
                // The zone has put the player out. It does not get back in by walking past.
                if before.is_some()
                    && self.board == before.map(Board::In)
                    && aboard(&self.view).is_none()
                {
                    self.board = Some(Board::OnFoot);
                }
            }
            (Link::Connected { .. }, ToClient::Alive) => {}
            (Link::Connected { session, .. }, ToClient::Gone { session: gone })
                if gone == *session =>
            {
                self.greet(now);
            }
            (Link::Connected { session, .. }, ToClient::Replaced { session: replaced })
                if replaced == *session =>
            {
                self.link = Link::Replaced;
                // The player who takes control back does not fire what was meant for then.
                self.forget_shots(self.last_shot);
                self.view.placed = None;
                self.view.connection = Connection::Replaced;
            }
            (
                Link::Greeting { .. } | Link::Connected { .. } | Link::Replaced,
                ToClient::Challenge { .. }
                | ToClient::Welcome { .. }
                | ToClient::Refused { .. }
                | ToClient::State { .. }
                | ToClient::Alive
                | ToClient::Gone { .. }
                | ToClient::Replaced { .. },
            ) => return,
        }
        self.heard = Some(now);
    }

    /// Stops repeating the shots up to the number `last`.
    fn forget_shots(&mut self, last: ShotNumber) {
        let waiting = self.shots.as_slice().iter().copied();
        self.shots = Shots::new(waiting.filter(|shot| shot.number > last)).unwrap_or_default();
    }

    fn speak(&mut self, now: Duration, gateway: SocketAddr, net: &mut impl Datagrams) {
        match &mut self.link {
            Link::Greeting {
                nonce,
                cookie,
                next_hello,
            } => {
                if now >= *next_hello {
                    *next_hello = now + HELLO_EVERY;
                    let hello = FromClient::Hello {
                        version: VERSION,
                        nonce: *nonce,
                        entity: self.view.own,
                        cookie: *cookie,
                    };
                    net.send(gateway, &hello.encode());
                }
            }
            Link::Connected {
                session,
                next_input,
                ..
            } => {
                if now >= *next_input {
                    // A late update sends one input, not all those it missed.
                    *next_input += INPUT_EVERY;
                    if *next_input <= now {
                        *next_input = now + INPUT_EVERY;
                    }
                    self.sequence.0 = self.sequence.0.saturating_add(1);
                    let motion = self.motion.filter(|motion| {
                        let driving = self.view.driving();
                        driving.is_some_and(|driving| driving.placed == motion.placed)
                    });
                    let input = FromClient::Input {
                        session: *session,
                        sequence: self.sequence,
                        seen: self.view.tick,
                        wish: self.wish,
                        shots: self.shots,
                        board: self.board,
                        motion,
                    };
                    net.send(gateway, &input.encode());
                }
            }
            Link::Replaced => {}
        }
    }

    /// Takes the states that are newer than what was shown of each entity.
    fn show(
        &mut self,
        tick: Tick,
        applied: Option<Sequence>,
        placed: Option<Tick>,
        entities: Vec<EntityState>,
    ) {
        let view = &mut self.view;
        view.age += tick.0.saturating_sub(view.tick.0).min(LONGEST_STEP);
        view.tick = view.tick.max(tick);
        view.applied = view.applied.max(applied);
        if tick.0 + TOO_OLD <= view.tick.0 {
            return;
        }
        for state in entities {
            let shown = view
                .entities
                .get(&state.id)
                .map(|sighting| sighting.tick)
                .or_else(|| self.left.get(&state.id).copied());
            if shown.is_none_or(|shown| tick > shown) {
                self.left.remove(&state.id);
                // It comes with the player's own entity, and is as new as that.
                if state.id == view.own {
                    view.placed = placed;
                }
                let sighting = Sighting {
                    state,
                    tick,
                    heard: view.age,
                };
                view.entities.insert(state.id, sighting);
            }
        }
    }

    fn expire(&mut self) {
        let (left, age) = (&mut self.left, self.view.age);
        self.view.entities.retain(|&id, sighting| {
            let stays = age < sighting.heard + FORGET_AFTER;
            if !stays {
                left.insert(id, sighting.tick);
            }
            stays
        });
        // `show` refuses every state this old, so nothing needs to be remembered about it.
        let newest = self.view.tick.0;
        left.retain(|_, tick| tick.0 + TOO_OLD > newest);
    }
}

fn greeting(random: &mut Random, now: Duration) -> Link {
    Link::Greeting {
        nonce: random.next(),
        cookie: None,
        next_hello: now,
    }
}
