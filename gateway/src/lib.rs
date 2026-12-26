//! A player connects to a gateway, never to a zone.
//!
//! A [`Gateway`] has no socket and no clock. The caller gives it the time, as Unix time so that a later gateway is
//! later, and the bytes that came in. What it sends goes into [`Datagrams`], one for the players and one for the zone
//! servers, so that a player can never pass for a zone.
//!
//! It holds nothing about the world that the zone cannot say again: who is connected, and the newest states heard.
//!
//! It numbers its connections from its own clock until the snapshot store does. That clock can be wrong: see
//! `proofs/connection`.

mod cookie;
mod nearby;
mod round;
mod turns;

use std::{
    collections::{BTreeMap, VecDeque},
    mem,
    net::SocketAddr,
    slice,
    sync::{Mutex, PoisonError},
    thread,
    time::Duration,
};

use worldsim_core::{EntityId, TICKS_PER_SECOND};
use worldsim_network::{
    ConnectionId, Datagrams, FromClient, FromZone, Refusal, Session, ToClient, ToZone, VERSION,
    ZoneInput,
};

use cookie::Cookies;
pub use round::SIGHT;
use round::{Heards, Round, Space};
use turns::Turns;

/// What a player may be sent in one second, in bytes, with the UDP and IP headers: 1 Mbit.
pub const BYTES_PER_SECOND: u64 = 125_000;
/// A player who says nothing for this long is forgotten.
pub const SILENCE: Duration = Duration::from_secs(5);

/// A player can be sent this much at once: one round of the budget.
const BURST: u64 = BYTES_PER_SECOND / TICKS_PER_SECOND;
/// A player with nothing to be told gets [`ToClient::Alive`] after this long. Below 200 ms, so that a caller that
/// comes back a little late still keeps that promise.
const ALIVE_AFTER: Duration = Duration::from_millis(150);
/// A round waits this long for the other datagrams of a tick.
const SETTLE: Duration = Duration::from_millis(5);
/// Rounds are at least this far apart.
const BETWEEN_ROUNDS: Duration = Duration::from_millis(40);
const LISTEN_EVERY: Duration = Duration::from_secs(1);
/// How many datagrams of each side one [`Gateway::step`] reads before it goes on, so that a flood cannot hold it.
const PER_STEP: usize = 4096;
/// The threads of a round take this many players at a time.
const BATCH: usize = 16;
/// A round can take longer than a socket can hold what arrives. So after each batch, it takes up to this many
/// datagrams of each side.
const PER_READ: usize = 256;
/// A raised connection number gets a random part up to this much, so that two gateways that raise one at the same time
/// hardly ever give the same. In milliseconds, as the numbers are, it stays close to the clock.
const APART: u64 = 1000;
/// The most that waits for the end of a round. What comes beyond is lost, as in a full socket.
const MOST_WAITING: usize = 4 * PER_STEP;

/// A datagram read in the middle of a round.
enum Waiting {
    Zone(SocketAddr, Vec<u8>),
    Player(SocketAddr, Vec<u8>),
}

#[derive(Clone, Debug)]
pub struct Config {
    /// Every zone server, those that have no zone yet included. Which one has which part of the world is not the
    /// business of a gateway: it hears where each entity is.
    pub zones: Vec<SocketAddr>,
    /// Nobody gets a session beyond this many.
    pub most_players: usize,
    /// How many threads share the work of a round, if [`Datagrams::for_another_thread`] lets more than one send. What
    /// each player gets does not depend on it.
    pub threads: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// Welcomed, and has not sent input yet.
    Waits,
    /// The connection of its entity.
    Plays,
    /// A later connection has its entity. It gets nothing but that news, for as long as it sends input.
    Replaced,
}

struct Player {
    address: SocketAddr,
    /// Of its hello.
    nonce: u64,
    entity: EntityId,
    connection: ConnectionId,
    /// The zone has said that this connection has the entity.
    had: bool,
    standing: Standing,
    heard_at: Duration,
    sent_at: Duration,
    /// Bytes that it may be sent now.
    credit: u64,
    credited_at: Duration,
    /// Of the entities around it.
    turns: Turns,
}

impl Player {
    fn refill(&mut self, now: Duration) {
        let since = now
            .saturating_sub(self.credited_at)
            .min(Duration::from_secs(1));
        let bytes = u64::try_from(since.as_micros()).unwrap_or(0) * BYTES_PER_SECOND / 1_000_000;
        self.credit = (self.credit + bytes).min(BURST);
        self.credited_at = now;
    }

    fn send(&mut self, now: Duration, datagram: &[u8], to: &mut (impl Datagrams + ?Sized)) {
        let cost = (datagram.len() + header(self.address)) as u64;
        self.credit = self.credit.saturating_sub(cost);
        self.sent_at = now;
        to.send(self.address, datagram);
    }
}

/// The bytes of the UDP and IP headers.
fn header(address: SocketAddr) -> usize {
    match address {
        SocketAddr::V4(_) => 28,
        SocketAddr::V6(_) => 48,
    }
}

/// The gateway. `R` gives random numbers that nobody can guess, such as those of the operating system.
pub struct Gateway<R> {
    config: Config,
    random: R,
    cookies: Cookies,
    players: BTreeMap<Session, Player>,
    /// The same hello again gets the same session.
    hellos: BTreeMap<(SocketAddr, u64), Session>,
    /// The connection of each entity that plays.
    playing: BTreeMap<EntityId, Session>,
    last_connection: u64,
    heard: Heards,
    /// When the oldest news that no round has sent came in.
    news_since: Option<Duration>,
    round_at: Duration,
    rounds: u64,
    listened_at: Option<Duration>,
    waiting: VecDeque<Waiting>,
    /// The inputs that leave for each zone server at the next [`Gateway::update`].
    for_zones: BTreeMap<SocketAddr, Vec<ZoneInput>>,
}

impl<R: FnMut() -> u64> Gateway<R> {
    pub fn new(config: Config, mut random: R) -> Self {
        let cookies = Cookies::new([random(), random()]);
        Self {
            config,
            random,
            cookies,
            players: BTreeMap::new(),
            hellos: BTreeMap::new(),
            playing: BTreeMap::new(),
            last_connection: 0,
            heard: Heards::default(),
            news_since: None,
            round_at: Duration::ZERO,
            rounds: 0,
            listened_at: None,
            waiting: VecDeque::new(),
            for_zones: BTreeMap::new(),
        }
    }

    /// How many sessions there are.
    pub fn players(&self) -> usize {
        self.players.len()
    }

    /// How many entities it has a state of.
    pub fn entities(&self) -> usize {
        self.heard.len()
    }

    /// Reads what came on both sides, then [`update`](Self::update). Call it every few milliseconds.
    pub fn step(&mut self, now: Duration, players: &mut impl Datagrams, zone: &mut impl Datagrams) {
        self.handle_waiting(now, players);
        for _ in 0..PER_STEP {
            let Some((from, bytes)) = zone.receive() else {
                break;
            };
            self.from_zone(now, from, &bytes);
        }
        for _ in 0..PER_STEP {
            let Some((from, bytes)) = players.receive() else {
                break;
            };
            self.from_player(now, from, &bytes, players);
        }
        self.update(now, players, zone);
    }

    fn handle_waiting(&mut self, now: Duration, players: &mut impl Datagrams) {
        while let Some(waiting) = self.waiting.pop_front() {
            match waiting {
                Waiting::Zone(from, bytes) => self.from_zone(now, from, &bytes),
                Waiting::Player(from, bytes) => self.from_player(now, from, &bytes, players),
            }
        }
    }

    /// One datagram from whoever says it is a zone server.
    pub fn from_zone(&mut self, now: Duration, from: SocketAddr, bytes: &[u8]) {
        if !self.config.zones.contains(&from) {
            return;
        }
        let Ok(FromZone::States { tick, states }) = FromZone::decode(bytes) else {
            return;
        };
        // Noted at once and not at the next input: the zone may name another connection before that one comes.
        self.heard.hear(from, tick, states, |entity, connection| {
            let player = self
                .playing
                .get(&entity)
                .and_then(|session| self.players.get_mut(session));
            if let Some(player) = player.filter(|player| player.connection == connection) {
                player.had = true;
            }
        });
        if self.heard.has_news() {
            self.news_since.get_or_insert(now);
        }
    }

    /// One datagram from whoever says it is a player. What it has for a zone server leaves at the next
    /// [`update`](Self::update), with what the other players have.
    pub fn from_player(
        &mut self,
        now: Duration,
        from: SocketAddr,
        bytes: &[u8],
        players: &mut impl Datagrams,
    ) {
        let Ok(message) = FromClient::decode(bytes) else {
            return;
        };
        match message {
            FromClient::Hello {
                version,
                nonce,
                entity,
                cookie,
            } => {
                let answer = self.hello(now, from, version, nonce, entity, cookie);
                answer_within(bytes.len(), from, &answer, players);
            }
            FromClient::Input {
                session,
                sequence,
                seen,
                wish,
                shots,
                board,
                motion,
            } => {
                let answer = |answer, players: &mut _| {
                    answer_within(bytes.len(), from, &answer, players);
                };
                let Some(player) = self.players.get_mut(&session) else {
                    answer(ToClient::Gone { session }, players);
                    return;
                };
                // From another address, the session does not move: the client has to prove the new address with a
                // new hello. Otherwise one copied packet could turn the states of a player against someone else.
                let moved = player.address != from;
                if !moved {
                    player.heard_at = now;
                }
                let (entity, mut connection) = (player.entity, player.connection);
                let later = self
                    .heard
                    .controller(entity)
                    .filter(|&(of, _)| of > connection);
                let standing = player.standing;
                if standing == Standing::Replaced || (later.is_some() && player.had) {
                    self.replace(session);
                    answer(ToClient::Replaced { session }, players);
                    return;
                }
                if moved {
                    answer(ToClient::Gone { session }, players);
                    return;
                }
                if standing != Standing::Plays && !self.take_over(session, players) {
                    return;
                }
                if let Some((of, since)) = later {
                    // The zone never named this connection. So the other one was there first and a clock is wrong, or
                    // both came in the same tick, and either may have the entity. An input from before the player saw the other in control may be a late one, of a client that has
                    // left through another gateway. The next ones will do.
                    if seen < since {
                        return;
                    }
                    connection = self.raise(session, of);
                }
                let input = ZoneInput {
                    entity,
                    connection,
                    sequence,
                    seen,
                    wish,
                    shots,
                    board,
                    motion,
                };
                // The zone that sent the newest state of the entity has it. Without one, whichever has it takes the input,
                // and the others ignore it: a new player, one on its way between two zones, or one whose server died.
                let has_it = self.heard.zone_of(entity);
                let takers = has_it.as_ref().map_or(&*self.config.zones, slice::from_ref);
                for &to in takers {
                    self.for_zones.entry(to).or_default().push(input);
                }
            }
            FromClient::Bye { session } => {
                if self
                    .players
                    .get(&session)
                    .is_some_and(|p| p.address == from)
                {
                    self.forget(session);
                }
            }
        }
    }

    fn hello(
        &mut self,
        now: Duration,
        from: SocketAddr,
        version: u32,
        nonce: u64,
        entity: EntityId,
        cookie: Option<u64>,
    ) -> ToClient {
        let refused = |reason| ToClient::Refused { nonce, reason };
        if version != VERSION {
            return refused(Refusal::Version);
        }
        if !cookie.is_some_and(|cookie| self.cookies.accepts(now, from, cookie)) {
            let cookie = self.cookies.make(now, from);
            return ToClient::Challenge { nonce, cookie };
        }
        if let Some(&session) = self.hellos.get(&(from, nonce)) {
            return ToClient::Welcome { nonce, session };
        }
        // One address waits for one welcome at a time, so that one socket cannot take every place.
        let waiting: Vec<Session> = self
            .hellos
            .range((from, 0)..=(from, u64::MAX))
            .map(|(_, &session)| session)
            .filter(|session| {
                self.players
                    .get(session)
                    .is_some_and(|p| p.standing == Standing::Waits)
            })
            .collect();
        for session in waiting {
            self.forget(session);
        }
        if self.players.len() >= self.config.most_players {
            return refused(Refusal::Full);
        }
        let mut session = Session((self.random)());
        while self.players.contains_key(&session) {
            session = Session((self.random)());
        }
        let now_ms = u64::try_from(now.as_millis()).unwrap_or(u64::MAX);
        self.last_connection = now_ms.max(self.last_connection.saturating_add(1));
        self.hellos.insert((from, nonce), session);
        self.players.insert(
            session,
            Player {
                address: from,
                nonce,
                entity,
                connection: ConnectionId(self.last_connection),
                had: false,
                standing: Standing::Waits,
                heard_at: now,
                sent_at: now,
                credit: BURST,
                credited_at: now,
                turns: Turns::default(),
            },
        );
        ToClient::Welcome { nonce, session }
    }

    /// Makes `session` the connection of its entity, and replaces the one that was. A connection takes over with its
    /// first input, not with its hello: a late copy of an old hello opens a session that never says anything, and
    /// takes nothing from anyone. A session older than the one that plays is the one replaced, and `false` comes back.
    fn take_over(&mut self, session: Session, players: &mut impl Datagrams) -> bool {
        let Some(player) = self.players.get(&session) else {
            return false;
        };
        let (entity, connection) = (player.entity, player.connection);
        let other = self.playing.get(&entity).copied();
        let other_connection = other.and_then(|other| Some(self.players.get(&other)?.connection));
        let wins = other_connection.is_none_or(|theirs| theirs < connection);
        let loser = if wins { other } else { Some(session) };
        if wins {
            if let Some(player) = self.players.get_mut(&session) {
                player.standing = Standing::Plays;
            }
            self.playing.insert(entity, session);
        }
        if let Some(loser) = loser {
            self.replace(loser);
            // Said again to each input it still sends, in case this is lost.
            if let Some(player) = self.players.get(&loser) {
                for datagram in (ToClient::Replaced { session: loser }).encode() {
                    players.send(player.address, &datagram);
                }
            }
        }
        wins
    }

    /// Gives `session` a connection number above `other`, as if it had just connected.
    fn raise(&mut self, session: Session, other: ConnectionId) -> ConnectionId {
        let above = 1 + (self.random)() % APART;
        self.last_connection = self.last_connection.max(other.0).saturating_add(above);
        let connection = ConnectionId(self.last_connection);
        if let Some(player) = self.players.get_mut(&session) {
            player.connection = connection;
        }
        connection
    }

    fn replace(&mut self, session: Session) {
        if let Some(player) = self.players.get_mut(&session) {
            player.standing = Standing::Replaced;
            if self.playing.get(&player.entity) == Some(&session) {
                self.playing.remove(&player.entity);
            }
        }
    }

    fn forget(&mut self, session: Session) {
        if let Some(player) = self.players.remove(&session) {
            self.hellos.remove(&(player.address, player.nonce));
            if self.playing.get(&player.entity) == Some(&session) {
                self.playing.remove(&player.entity);
            }
        }
    }

    /// What is due at this time: states or a sign of life to the players, a call to the zone server.
    pub fn update(
        &mut self,
        now: Duration,
        players: &mut impl Datagrams,
        zone: &mut impl Datagrams,
    ) {
        self.handle_waiting(now, players);
        // Before the round, which takes long.
        for (to, inputs) in mem::take(&mut self.for_zones) {
            for datagram in ToZone::Inputs(inputs).encode() {
                zone.send(to, &datagram);
            }
        }
        if self
            .listened_at
            .is_none_or(|at| now.saturating_sub(at) >= LISTEN_EVERY)
        {
            self.listened_at = Some(now);
            for &to in &self.config.zones {
                for datagram in ToZone::Listen.encode() {
                    zone.send(to, &datagram);
                }
            }
        }

        let silent: Vec<Session> = self
            .players
            .iter()
            .filter(|(_, player)| now.saturating_sub(player.heard_at) >= SILENCE)
            .map(|(&session, _)| session)
            .collect();
        for session in silent {
            self.forget(session);
        }

        if self.news_since.is_some_and(|since| now >= since + SETTLE)
            && now >= self.round_at + BETWEEN_ROUNDS
        {
            self.news_since = None;
            self.round_at = now;
            self.round(now, players, zone);
        }

        for player in self.players.values_mut() {
            if player.standing != Standing::Replaced
                && now.saturating_sub(player.sent_at) >= ALIVE_AFTER
            {
                player.refill(now);
                for datagram in ToClient::Alive.encode() {
                    player.send(now, &datagram, players);
                }
            }
        }
    }

    fn round(&mut self, now: Duration, players: &mut impl Datagrams, zone: &mut impl Datagrams) {
        let round = self.heard.round();
        let mut playing: Vec<&mut Player> = self
            .players
            .values_mut()
            .filter(|player| player.standing == Standing::Plays)
            .collect();
        if playing.is_empty() {
            return;
        }
        // Each round starts somewhere else: if the network only takes the first part of a round, it is not always
        // the same players who miss the rest.
        self.rounds += 1;
        let mixed = self.rounds.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32;
        let start = usize::try_from(mixed).unwrap_or(0) % playing.len();
        playing.rotate_left(start);

        let threads = self.config.threads.min(playing.len().div_ceil(BATCH));
        let batches = Mutex::new(playing.chunks_mut(BATCH));
        let next = || {
            batches
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .next()
        };
        let (round, heard) = (&round, &self.heard);
        thread::scope(|scope| {
            for _ in 1..threads {
                let Some(mut sender) = players.for_another_thread() else {
                    break;
                };
                scope.spawn(move || {
                    let mut space = Space::default();
                    while let Some(batch) = next() {
                        serve(now, batch, round, heard, &mut space, &mut *sender);
                    }
                });
            }
            let mut space = Space::default();
            while let Some(batch) = next() {
                serve(now, batch, round, heard, &mut space, players);
                read_ahead(&mut self.waiting, players, zone);
            }
        });
    }
}

fn serve(
    now: Duration,
    batch: &mut [&mut Player],
    round: &Round,
    heard: &Heards,
    space: &mut Space,
    to: &mut (impl Datagrams + ?Sized),
) {
    for player in batch {
        player.refill(now);
        // Out of the player while its datagrams leave, since sending takes the whole player.
        let mut turns = mem::take(&mut player.turns);
        round.datagrams(
            heard,
            player.entity,
            player.connection,
            usize::try_from(player.credit).unwrap_or(0),
            header(player.address),
            &mut turns,
            space,
            |datagram| player.send(now, datagram, to),
        );
        player.turns = turns;
    }
}

/// Empties the sockets without acting on anything yet: the round goes on with what it started with.
fn read_ahead(
    waiting: &mut VecDeque<Waiting>,
    players: &mut impl Datagrams,
    zone: &mut impl Datagrams,
) {
    for _ in 0..PER_READ {
        let Some((from, bytes)) = zone.receive() else {
            break;
        };
        if waiting.len() < MOST_WAITING {
            waiting.push_back(Waiting::Zone(from, bytes));
        }
    }
    for _ in 0..PER_READ {
        let Some((from, bytes)) = players.receive() else {
            break;
        };
        if waiting.len() < MOST_WAITING {
            waiting.push_back(Waiting::Player(from, bytes));
        }
    }
}

/// Nothing is sent to an unproven address that is larger than what it sent, so that nobody can use a gateway to flood
/// someone else.
fn answer_within(question: usize, to: SocketAddr, answer: &ToClient, players: &mut impl Datagrams) {
    for datagram in answer.encode() {
        if datagram.len() <= question {
            players.send(to, &datagram);
        }
    }
}
