//! A player connects to a gateway, never to a zone.
//!
//! A [`Gateway`] has no socket and no clock. The caller gives it the time, as Unix time so that a later gateway is
//! later, and the bytes that came in. What it sends goes into [`Datagrams`], one for the players and one for the zone
//! server, so that a player can never pass for the zone.
//!
//! It holds nothing about the world that the zone cannot say again: who is connected, and the newest states heard.

mod cookie;
mod nearby;
mod round;

use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    time::Duration,
};

use worldsim_core::{EntityId, TICKS_PER_SECOND, Tick, Wish};
use worldsim_network::{
    ConnectionId, Datagrams, FromClient, FromZone, Refusal, Sequence, Session, ToClient, ToZone,
    VERSION,
};

use cookie::Cookies;
use round::Heards;
pub use round::SIGHT;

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

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub zone: SocketAddr,
    /// Nobody gets a session beyond this many.
    pub most_players: usize,
}

struct Player {
    address: SocketAddr,
    /// Of its hello.
    nonce: u64,
    entity: EntityId,
    connection: ConnectionId,
    /// It has sent input, so it is the connection of its entity.
    plays: bool,
    heard_at: Duration,
    sent_at: Duration,
    /// Bytes that it may be sent now.
    credit: u64,
    credited_at: Duration,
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

    fn send(&mut self, now: Duration, datagram: &[u8], to: &mut impl Datagrams) {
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
        for _ in 0..PER_STEP {
            let Some((from, bytes)) = zone.receive() else {
                break;
            };
            if from == self.config.zone {
                self.from_zone(now, &bytes);
            }
        }
        for _ in 0..PER_STEP {
            let Some((from, bytes)) = players.receive() else {
                break;
            };
            self.from_player(now, from, &bytes, players, zone);
        }
        self.update(now, players, zone);
    }

    /// One datagram from the zone server.
    pub fn from_zone(&mut self, now: Duration, bytes: &[u8]) {
        let Ok(FromZone::States { tick, states }) = FromZone::decode(bytes) else {
            return;
        };
        self.heard.hear(tick, states);
        if self.heard.has_news() {
            self.news_since.get_or_insert(now);
        }
    }

    /// One datagram from whoever says it is a player.
    pub fn from_player(
        &mut self,
        now: Duration,
        from: SocketAddr,
        bytes: &[u8],
        players: &mut impl Datagrams,
        zone: &mut impl Datagrams,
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
            } => {
                // From another address, the session does not move: the client has to prove the new address with a
                // new hello. Otherwise one copied packet could turn the states of a player against someone else.
                if self.players.get(&session).is_none_or(|p| p.address != from) {
                    answer_within(bytes.len(), from, &ToClient::Gone { session }, players);
                    return;
                }
                self.input(now, session, sequence, seen, wish, players, zone);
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
            .filter(|session| self.players.get(session).is_some_and(|p| !p.plays))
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
                plays: false,
                heard_at: now,
                sent_at: now,
                credit: BURST,
                credited_at: now,
            },
        );
        ToClient::Welcome { nonce, session }
    }

    #[expect(clippy::too_many_arguments, reason = "the fields of one message")]
    fn input(
        &mut self,
        now: Duration,
        session: Session,
        sequence: Sequence,
        seen: Tick,
        wish: Wish,
        players: &mut impl Datagrams,
        zone: &mut impl Datagrams,
    ) {
        let Some(player) = self.players.get_mut(&session) else {
            return;
        };
        player.heard_at = now;
        let (entity, connection) = (player.entity, player.connection);
        if !player.plays && !self.take_over(session, players) {
            return;
        }
        let input = ToZone::Input {
            entity,
            connection,
            sequence,
            seen,
            wish,
        };
        zone.send(self.config.zone, &input.encode());
    }

    /// Makes `session` the connection of its entity, unless a later one already is. A connection takes over with its
    /// first input, not with its hello: a late copy of an old hello opens a session that never says anything, and
    /// takes nothing from anyone. The one that loses is told `Gone` and forgotten. `false` if that is this one.
    fn take_over(&mut self, session: Session, players: &mut impl Datagrams) -> bool {
        let Some(&Player {
            entity, connection, ..
        }) = self.players.get(&session)
        else {
            return false;
        };
        let other = self.playing.get(&entity).copied();
        let other_connection = other.and_then(|other| Some(self.players.get(&other)?.connection));
        let wins = other_connection.is_none_or(|theirs| theirs < connection);
        let loser = if wins { other } else { Some(session) };
        if wins {
            if let Some(player) = self.players.get_mut(&session) {
                player.plays = true;
            }
            self.playing.insert(entity, session);
        }
        if let Some(loser) = loser {
            if let Some(address) = self.players.get(&loser).map(|player| player.address) {
                for datagram in (ToClient::Gone { session: loser }).encode() {
                    players.send(address, &datagram);
                }
            }
            self.forget(loser);
        }
        wins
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
        if self
            .listened_at
            .is_none_or(|at| now.saturating_sub(at) >= LISTEN_EVERY)
        {
            self.listened_at = Some(now);
            zone.send(self.config.zone, &ToZone::Listen.encode());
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
            self.round(now, players);
        }

        for player in self.players.values_mut() {
            if now.saturating_sub(player.sent_at) >= ALIVE_AFTER {
                player.refill(now);
                for datagram in ToClient::Alive.encode() {
                    player.send(now, &datagram, players);
                }
            }
        }
    }

    fn round(&mut self, now: Duration, players: &mut impl Datagrams) {
        let round = self.heard.round();
        let playing: BTreeSet<Session> = self.playing.values().copied().collect();
        if playing.is_empty() {
            return;
        }
        // Each round starts somewhere else: if the network only takes the first part of a round, it is not always
        // the same players who miss the rest.
        self.rounds += 1;
        let mixed = self.rounds.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32;
        let start = playing
            .iter()
            .nth(usize::try_from(mixed).unwrap_or(0) % playing.len())
            .copied()
            .unwrap_or(Session(0));
        let mut found = Vec::new();
        for session in playing.range(start..).chain(playing.range(..start)) {
            let Some(player) = self.players.get_mut(session) else {
                continue;
            };
            player.refill(now);
            let datagrams = round.datagrams(
                &self.heard,
                player.entity,
                player.connection,
                usize::try_from(player.credit).unwrap_or(0),
                header(player.address),
                &mut found,
            );
            for datagram in datagrams {
                player.send(now, &datagram, players);
            }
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
