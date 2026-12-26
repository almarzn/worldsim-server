//! What a player and a zone server see of a gateway, on a network that the test holds in its hand.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::wildcard_enum_match_arm,
    clippy::assert_is_empty,
    reason = "a test stops at the first surprise"
)]

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use worldsim_core::{
    Board, EntityId, EntityState, Health, KindId, Lean, Motion, Shot, ShotNumber, Shots, StanceId,
    Tick, Vec3, Wish,
};
use worldsim_gateway::{BYTES_PER_SECOND, Config, Gateway, SIGHT, SILENCE};
use worldsim_network::{
    ConnectionId, Controlled, Datagrams, FromClient, FromZone, Refusal, Sequence, Session,
    ToClient, ToZone, VERSION, ZoneEntity, ZoneInput,
};

const MS: Duration = Duration::from_millis(1);

/// The inputs in a datagram to a zone server.
fn inputs_of(datagram: &[u8]) -> Vec<ZoneInput> {
    match ToZone::decode(datagram).unwrap() {
        ToZone::Inputs(inputs) => inputs,
        ToZone::Listen => Vec::new(),
    }
}

/// Keeps what is sent, and hands out what was put in.
#[derive(Default)]
struct Wire {
    sent: Sent,
    arriving: VecDeque<(SocketAddr, Vec<u8>)>,
    /// Given again and again, as a flood would.
    flood: Option<(SocketAddr, Vec<u8>)>,
    /// What arrives while the gateway sends, one datagram for each that it sends.
    coming: VecDeque<(SocketAddr, Vec<u8>)>,
    /// How many datagrams the socket holds. What comes when it is full is lost.
    holds: Option<usize>,
}

impl Datagrams for Wire {
    fn send(&mut self, to: SocketAddr, payload: &[u8]) {
        self.sent.push((to, payload.to_vec()));
        if let Some(next) = self.coming.pop_front()
            && self.holds.is_none_or(|holds| self.arriving.len() < holds)
        {
            self.arriving.push_back(next);
        }
    }

    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        self.arriving.pop_front().or_else(|| self.flood.clone())
    }
}

fn address(n: u8) -> SocketAddr {
    SocketAddr::from(([10, 0, 0, n], 4000))
}

fn zone_address() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 9))
}

/// Of the server of the zone next to it.
fn next_door() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 2], 9))
}

fn numbers(mut state: u64) -> impl FnMut() -> u64 {
    move || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mixed = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed ^ (mixed >> 31)
    }
}

fn entity(id: u64, x: f32, y: f32) -> ZoneEntity {
    ZoneEntity {
        state: EntityState {
            id: EntityId(id),
            kind: KindId::default(),
            stance: StanceId::default(),
            health: Health::FULL,
            position: Vec3::new(x, y, 0.0),
            velocity: Vec3::new(1.0, 0.0, 0.0),
            heading: 0.0,
            lean: Lean::default(),
            aboard: None,
        },
        controlled: None,
    }
}

/// Entities two meters apart, in rows.
fn crowd(count: u64, row: u64) -> Vec<ZoneEntity> {
    (1..=count)
        .map(|id| {
            let along = |n: u64| f32::from(u16::try_from(n).unwrap()) * 2.0;
            entity(id, along(id % row), along(id / row))
        })
        .collect()
}

struct Run<R> {
    gateway: Gateway<R>,
    players: Wire,
    zone: Wire,
    now: Duration,
    sessions: BTreeMap<u8, Session>,
}

fn run() -> Run<impl FnMut() -> u64> {
    run_with(100, 1)
}

fn run_with(most_players: usize, threads: usize) -> Run<impl FnMut() -> u64> {
    run_between(vec![zone_address()], most_players, threads)
}

fn run_between(
    zones: Vec<SocketAddr>,
    most_players: usize,
    threads: usize,
) -> Run<impl FnMut() -> u64> {
    let config = Config {
        zones,
        most_players,
        threads,
    };
    Run {
        gateway: Gateway::new(config, numbers(7)),
        players: Wire::default(),
        zone: Wire::default(),
        now: Duration::from_secs(1_700_000_000),
        sessions: BTreeMap::new(),
    }
}

impl<R: FnMut() -> u64> Run<R> {
    fn send(&mut self, from: SocketAddr, bytes: &[u8]) {
        self.gateway
            .from_player(self.now, from, bytes, &mut self.players);
        self.gateway
            .update(self.now, &mut self.players, &mut self.zone);
    }

    /// What the gateway sent to players since the last call.
    fn heard(&mut self) -> Vec<(SocketAddr, ToClient)> {
        self.players
            .sent
            .drain(..)
            .map(|(to, bytes)| (to, ToClient::decode(&bytes).unwrap()))
            .collect()
    }

    fn heard_by(&mut self, who: SocketAddr) -> Vec<ToClient> {
        self.heard()
            .into_iter()
            .filter_map(|(to, message)| (to == who).then_some(message))
            .collect()
    }

    fn inputs(&mut self) -> Vec<(EntityId, ConnectionId, Sequence)> {
        self.zone
            .sent
            .drain(..)
            .flat_map(|(_, bytes)| inputs_of(&bytes))
            .map(|input| (input.entity, input.connection, input.sequence))
            .collect()
    }

    /// Which zone servers got an input since the last call, in the order of the sending.
    fn asked(&mut self) -> Vec<SocketAddr> {
        self.zone
            .sent
            .drain(..)
            .flat_map(|(to, bytes)| inputs_of(&bytes).into_iter().map(move |_| to))
            .collect()
    }

    fn hello(&mut self, from: SocketAddr, nonce: u64, id: u64, cookie: Option<u64>) -> ToClient {
        let hello = FromClient::Hello {
            version: VERSION,
            nonce,
            entity: EntityId(id),
            cookie,
        };
        self.send(from, &hello.encode());
        self.heard_by(from).pop().unwrap()
    }

    fn cookie(&mut self, from: SocketAddr, nonce: u64, id: u64) -> u64 {
        match self.hello(from, nonce, id, None) {
            ToClient::Challenge { cookie, .. } => cookie,
            other => panic!("{other:?}"),
        }
    }

    fn welcome(&mut self, from: SocketAddr, nonce: u64, id: u64) -> Session {
        let cookie = self.cookie(from, nonce, id);
        match self.hello(from, nonce, id, Some(cookie)) {
            ToClient::Welcome { session, .. } => session,
            other => panic!("{other:?}"),
        }
    }

    fn input(&mut self, from: SocketAddr, session: Session, sequence: u32) {
        self.input_after(from, session, sequence, 1);
    }

    /// Sent when the newest tick on screen was `seen`.
    fn input_after(&mut self, from: SocketAddr, session: Session, sequence: u32, seen: u64) {
        let input = FromClient::Input {
            session,
            sequence: Sequence(sequence),
            seen: Tick(seen),
            wish: Wish::STAY,
            shots: Shots::NONE,
            board: None,
            motion: None,
        };
        self.send(from, &input.encode());
    }

    /// Connected and playing, as a client that has sent its first input.
    fn join(&mut self, n: u8, id: u64) -> Session {
        let session = self.welcome(address(n), 1, id);
        self.input(address(n), session, 1);
        self.sessions.insert(n, session);
        session
    }

    fn states(&mut self, tick: u64, states: Vec<ZoneEntity>) {
        self.states_of(zone_address(), tick, states);
    }

    fn states_of(&mut self, zone: SocketAddr, tick: u64, states: Vec<ZoneEntity>) {
        let message = FromZone::States {
            tick: Tick(tick),
            states,
        };
        for datagram in message.encode() {
            self.gateway.from_zone(self.now, zone, &datagram);
        }
    }

    fn pass(&mut self, time: Duration) {
        let end = self.now + time;
        while self.now < end {
            self.now += 10 * MS;
            self.gateway
                .update(self.now, &mut self.players, &mut self.zone);
        }
    }

    /// The zone says this at this tick, and the gateway has a round.
    fn tick(&mut self, tick: u64, states: Vec<ZoneEntity>) -> Vec<(SocketAddr, ToClient)> {
        self.players.sent.clear();
        self.states(tick, states);
        self.pass(50 * MS);
        self.heard()
    }
}

/// The entities that a player was sent, in order, with the tick of each.
fn seen(messages: &[(SocketAddr, ToClient)], who: SocketAddr) -> Vec<(u64, u64)> {
    messages
        .iter()
        .filter(|(to, _)| *to == who)
        .filter_map(|(_, message)| match message {
            ToClient::State { tick, entities, .. } => {
                Some(entities.iter().map(|one| (one.id.0, tick.0)))
            }
            _ => None,
        })
        .flatten()
        .collect()
}

fn ids(messages: &[(SocketAddr, ToClient)], who: SocketAddr) -> Vec<u64> {
    seen(messages, who).into_iter().map(|(id, _)| id).collect()
}

#[test]
fn an_address_without_its_cookie_costs_nothing_and_gets_no_more_than_it_sent() {
    let mut run = run();
    let hello = |version| {
        FromClient::Hello {
            version,
            nonce: 1,
            entity: EntityId(1),
            cookie: None,
        }
        .encode()
    };
    let session = Session(u64::MAX);
    let questions = [
        hello(VERSION),
        hello(VERSION + 1),
        FromClient::Bye { session }.encode(),
        FromClient::Input {
            session,
            sequence: Sequence(0),
            seen: Tick(0),
            wish: Wish::STAY,
            shots: Shots::NONE,
            board: None,
            motion: None,
        }
        .encode(),
        // The shortest datagrams that are still messages: an input and a goodbye with every field at 0.
        vec![0x12, 0x00],
        vec![0x1a, 0x00],
        Vec::new(),
        vec![0xff; 40],
    ];
    for (n, question) in (0..).zip(&questions) {
        run.send(address(n), question);
        let answered: usize = run.players.sent.drain(..).map(|(_, a)| a.len()).sum();
        assert!(answered <= question.len(), "{question:?} got {answered}");
    }
    assert_eq!(run.gateway.players(), 0);
    assert!(run.inputs().is_empty());
    assert_eq!(
        run.hello(address(1), 1, 1, None),
        run.hello(address(1), 1, 1, None),
        "a challenge needs nothing to be kept"
    );
    run.send(address(1), &hello(VERSION + 1));
    assert_eq!(
        run.heard_by(address(1)),
        [ToClient::Refused {
            nonce: 1,
            reason: Refusal::Version
        }]
    );
}

#[test]
fn a_cookie_is_for_one_address_and_one_gateway_and_stops_working() {
    let mut run = run();
    let cookie = run.cookie(address(1), 1, 1);
    let challenged = |answer| matches!(answer, ToClient::Challenge { .. });

    assert!(challenged(run.hello(address(2), 1, 1, Some(cookie))));
    let other_port = SocketAddr::new(address(1).ip(), address(1).port() + 1);
    assert!(challenged(run.hello(other_port, 1, 1, Some(cookie))));
    assert!(challenged(run.hello(address(1), 1, 1, Some(cookie ^ 1))));
    let mut other = Gateway::new(
        Config {
            zones: vec![zone_address()],
            most_players: 10,
            threads: 1,
        },
        numbers(8),
    );
    let hello = FromClient::Hello {
        version: VERSION,
        nonce: 1,
        entity: EntityId(1),
        cookie: Some(cookie),
    };
    let mut wire = Wire::default();
    let bytes = hello.encode();
    other.from_player(run.now, address(1), &bytes, &mut wire);
    assert!(challenged(ToClient::decode(&wire.sent[0].1).unwrap()));

    run.now += Duration::from_secs(9);
    assert!(matches!(
        run.hello(address(1), 2, 1, Some(cookie)),
        ToClient::Welcome { .. }
    ));
    run.now += Duration::from_secs(11);
    assert!(challenged(run.hello(address(1), 3, 1, Some(cookie))));
}

#[test]
fn the_same_hello_twice_is_one_session() {
    let mut run = run();
    let cookie = run.cookie(address(1), 5, 1);
    let first = run.hello(address(1), 5, 1, Some(cookie));
    let again = run.hello(address(1), 5, 1, Some(cookie));
    assert_eq!(first, again);
    assert_eq!(run.gateway.players(), 1);
}

#[test]
fn sessions_come_from_the_numbers_that_the_caller_gives() {
    let mut run = run();
    let mut expected = numbers(7);
    let _secret = [expected(), expected()];
    assert_eq!(run.welcome(address(1), 1, 1), Session(expected()));
    assert_eq!(run.welcome(address(2), 1, 2), Session(expected()));
}

#[test]
fn a_packet_from_another_address_moves_nothing_and_a_new_hello_does() {
    let mut run = run();
    let session = run.join(1, 1);
    run.inputs();

    run.input(address(2), session, 2);
    assert_eq!(run.heard_by(address(2)), [ToClient::Gone { session }]);
    run.send(address(2), &FromClient::Bye { session }.encode());
    assert!(run.inputs().is_empty());
    let round = run.tick(100, vec![entity(1, 0.0, 0.0)]);
    assert_eq!(ids(&round, address(1)), [1]);
    assert!(seen(&round, address(2)).is_empty());

    // The phone says hello from where it is now.
    let new = run.join(2, 1);
    assert_ne!(new, session);
    let round = run.tick(101, vec![entity(1, 0.0, 0.0)]);
    assert_eq!(ids(&round, address(2)), [1]);
    assert!(seen(&round, address(1)).is_empty());
}

#[test]
fn a_later_connection_has_a_higher_number_and_the_first_is_told() {
    let mut run = run();
    let first = run.join(1, 1);
    let second = run.welcome(address(2), 9, 1);
    assert!(run.heard_by(address(1)).is_empty(), "not before its input");
    run.input(address(2), second, 1);
    assert_eq!(
        run.heard_by(address(1)),
        [ToClient::Replaced { session: first }]
    );
    let inputs = run.inputs();
    let [(_, one, _), (_, two, _)] = inputs[..] else {
        panic!("{inputs:?}")
    };
    assert!(two > one, "{one:?} {two:?}");
    // That news may be lost: it is said again to each input, for much longer than a silent client is remembered.
    for sequence in 0..30 {
        run.pass(SILENCE / 10);
        run.input(address(2), second, sequence + 2);
        run.heard();
        run.input(address(1), first, sequence + 2);
        assert_eq!(
            run.heard_by(address(1)),
            [ToClient::Replaced { session: first }]
        );
        assert_eq!(run.inputs().len(), 1);
    }
    // It gets nothing on its own, and it does not come back when the second one leaves.
    run.pass(Duration::from_secs(1));
    assert_eq!(run.heard_by(address(1)), []);
    run.send(address(2), &FromClient::Bye { session: second }.encode());
    run.input(address(1), first, 100);
    assert_eq!(
        run.heard_by(address(1)),
        [ToClient::Replaced { session: first }]
    );
    assert_eq!(run.inputs(), []);
    run.pass(SILENCE);
    assert_eq!(run.gateway.players(), 0);
}

#[test]
fn a_session_that_is_older_than_the_one_that_plays_takes_nothing() {
    let mut run = run();
    let early = run.welcome(address(1), 1, 1);
    let late = run.join(2, 1);
    run.inputs();
    run.heard();
    run.input(address(1), early, 1);
    assert_eq!(
        run.heard_by(address(1)),
        [ToClient::Replaced { session: early }]
    );
    assert!(run.inputs().is_empty());
    run.input(address(2), late, 2);
    assert_eq!(run.inputs().len(), 1);
}

#[test]
fn a_late_copy_of_an_old_hello_takes_nothing_from_the_one_who_plays() {
    let mut run = run();
    let cookie = run.cookie(address(1), 1, 1);
    let ToClient::Welcome { session: old, .. } = run.hello(address(1), 1, 1, Some(cookie)) else {
        panic!("no welcome")
    };
    run.input(address(1), old, 1);
    let new = run.join(2, 1);
    run.heard();
    // The network repeats the first hello.
    run.hello(address(1), 1, 1, Some(cookie));
    run.inputs();
    run.input(address(2), new, 2);
    assert_eq!(run.inputs().len(), 1);
    assert!(run.heard_by(address(2)).is_empty());
}

#[test]
fn a_takeover_through_another_gateway_is_learned_from_the_zone() {
    let mut run = run();
    let session = run.join(1, 1);
    let (_, ours, _) = run.inputs()[0];
    let controlled = |connection| ZoneEntity {
        controlled: Some(Controlled {
            connection,
            sequence: Sequence(1),
            shot: ShotNumber(0),
            placed: None,
        }),
        ..entity(1, 0.0, 0.0)
    };
    run.tick(100, vec![controlled(ours)]);
    run.input(address(1), session, 2);
    assert_eq!(run.inputs().len(), 1);

    run.tick(101, vec![controlled(ConnectionId(ours.0 + 1))]);
    run.input(address(1), session, 3);
    assert_eq!(run.heard_by(address(1)), [ToClient::Replaced { session }]);
    assert!(run.inputs().is_empty());
}

/// The player says nothing between the two states, as when its input is lost.
#[test]
fn a_connection_that_had_the_entity_is_remembered_without_an_input() {
    let mut run = run();
    let session = run.join(1, 1);
    let (_, ours, _) = run.inputs()[0];
    let controlled = |connection| ZoneEntity {
        controlled: Some(Controlled {
            connection,
            sequence: Sequence(1),
            shot: ShotNumber(0),
            placed: None,
        }),
        ..entity(1, 0.0, 0.0)
    };
    run.tick(100, vec![controlled(ours)]);
    run.tick(101, vec![controlled(ConnectionId(ours.0 + 1))]);
    run.input_after(address(1), session, 2, 101);
    assert_eq!(run.heard_by(address(1)), [ToClient::Replaced { session }]);
    assert!(run.inputs().is_empty());
}

/// The other connection was there first, through a gateway whose clock is an hour ahead.
#[test]
fn a_connection_that_the_zone_never_had_takes_a_higher_number_than_the_one_it_hears_of() {
    let mut run = run();
    let ahead = run.now + Duration::from_secs(3600);
    let other = ConnectionId(u64::try_from(ahead.as_millis()).unwrap());
    let controlled = |connection| {
        vec![ZoneEntity {
            controlled: Some(Controlled {
                connection,
                sequence: Sequence(1),
                shot: ShotNumber(0),
                placed: None,
            }),
            ..entity(1, 0.0, 0.0)
        }]
    };
    run.tick(100, controlled(other));
    run.tick(101, controlled(other));
    let session = run.welcome(address(1), 1, 1);

    // It may have left long ago, by the time this one arrives.
    run.input_after(address(1), session, 1, 99);
    assert_eq!(run.inputs(), []);
    assert_eq!(run.heard_by(address(1)), []);
    let round = run.tick(102, controlled(other));
    assert_eq!(seen(&round, address(1)), [(1, 102)]);

    run.input_after(address(1), session, 2, 100);
    let inputs = run.inputs();
    let [(_, ours, Sequence(2))] = inputs[..] else {
        panic!("{inputs:?}")
    };
    assert!(ours > other, "{ours:?}");
    // It keeps this number, also while the zone has not heard of it yet.
    run.tick(103, controlled(other));
    run.input_after(address(1), session, 3, 103);
    assert_eq!(run.inputs(), [(EntityId(1), ours, Sequence(3))]);

    // Once the zone has had it, a higher number is a later connection.
    run.tick(104, controlled(ours));
    run.input_after(address(1), session, 4, 104);
    assert_eq!(run.inputs().len(), 1);
    run.tick(105, controlled(ConnectionId(ours.0 + 1)));
    run.input_after(address(1), session, 5, 105);
    assert_eq!(run.inputs(), []);
    assert_eq!(run.heard_by(address(1)), [ToClient::Replaced { session }]);
}

#[test]
fn the_number_of_a_connection_never_goes_back_with_the_clock() {
    let mut run = run();
    run.join(1, 1);
    run.now -= Duration::from_secs(1);
    run.join(2, 1);
    let inputs = run.inputs();
    assert!(inputs[1].1 > inputs[0].1, "{inputs:?}");
}

#[test]
fn applied_is_only_given_for_the_connection_that_the_zone_has() {
    let mut run = run();
    run.join(1, 1);
    let (_, first, _) = run.inputs()[0];
    let applied = |round: &[(SocketAddr, ToClient)], who| {
        round
            .iter()
            .find_map(|(to, message)| match message {
                ToClient::State { applied, .. } if *to == who => Some(*applied),
                _ => None,
            })
            .unwrap()
    };
    let controlled = |connection| ZoneEntity {
        controlled: Some(Controlled {
            connection,
            sequence: Sequence(40),
            shot: ShotNumber(0),
            placed: None,
        }),
        ..entity(1, 0.0, 0.0)
    };
    let round = run.tick(100, vec![controlled(first)]);
    assert_eq!(applied(&round, address(1)), Some(Sequence(40)));

    run.join(2, 1);
    // The zone has not heard of the new connection yet.
    let round = run.tick(101, vec![controlled(first)]);
    assert_eq!(applied(&round, address(2)), None);
}

/// The zone alone says which shots it fired, and a player that changes connection must learn of the earlier ones.
#[test]
fn shots_reach_the_zone_untouched_and_their_answer_every_connection() {
    let mut run = run();
    let session = run.join(1, 1);
    let shots = Shots::new((4..=5).map(|n| Shot {
        number: ShotNumber(n),
        seen: Tick(90 + u64::from(n)),
        at: Vec3::new(1.5, -2.25, 1.0),
    }))
    .unwrap();
    run.zone.sent.clear();
    let input = FromClient::Input {
        session,
        sequence: Sequence(9),
        seen: Tick(95),
        wish: Wish::STAY,
        shots,
        board: None,
        motion: None,
    };
    run.send(address(1), &input.encode());
    let ZoneInput {
        shots: got,
        connection,
        ..
    } = inputs_of(&run.zone.sent[0].1)[0];
    assert_eq!(got, shots);

    run.join(2, 1);
    let own = ZoneEntity {
        controlled: Some(Controlled {
            connection,
            sequence: Sequence(9),
            shot: ShotNumber(5),
            placed: None,
        }),
        ..entity(1, 0.0, 0.0)
    };
    let round = run.tick(100, vec![own, entity(2, 1.0, 0.0)]);
    let answers: Vec<ShotNumber> = round
        .iter()
        .filter_map(|(to, message)| match message {
            ToClient::State { shot, .. } if *to == address(2) => Some(*shot),
            _ => None,
        })
        .collect();
    assert_eq!(answers, [ShotNumber(5)]);
}

#[test]
fn a_player_gets_its_own_entity_then_the_nearest_within_sight() {
    let mut run = run();
    run.join(1, 50);
    let world = vec![
        entity(10, 200.0, 0.0),
        entity(11, 0.0, SIGHT + 0.1),
        entity(12, 3.0, 4.0),
        entity(13, -100.0, 0.0),
        entity(14, 250.0, 250.0),
        entity(15, -SIGHT, 0.0),
        entity(50, 0.0, 0.0),
    ];
    let round = run.tick(100, world);
    assert_eq!(ids(&round, address(1)), [50, 12, 13, 10, 15]);
}

/// Many players in a crowd that no budget can show whole.
#[test]
fn each_player_of_a_crowd_stays_within_its_budget_and_none_starves() {
    let mut run = run();
    let world = crowd(600, 25);
    for n in 1..=20 {
        run.join(n, u64::from(n));
    }
    let mut bytes = BTreeMap::new();
    let mut shown = BTreeMap::new();
    let mut first_served = BTreeSet::new();
    let seconds = 2;
    for tick in 0..20 * seconds {
        for n in 1..=20 {
            let session = run.sessions[&n];
            run.input(address(n), session, tick + 2);
        }
        run.players.sent.clear();
        run.states(u64::from(tick) + 100, world.clone());
        run.pass(50 * MS);
        first_served.insert(run.players.sent[0].0);
        for (to, datagram) in run.players.sent.drain(..) {
            *bytes.entry(to).or_insert(0) += datagram.len() as u64 + 28;
            if let ToClient::State { entities, .. } = ToClient::decode(&datagram).unwrap() {
                *shown.entry(to).or_insert(0) += entities.len();
            }
        }
    }
    assert_eq!(bytes.len(), 20);
    for (to, bytes) in &bytes {
        let most = BYTES_PER_SECOND * u64::from(seconds);
        assert!(*bytes <= most + BYTES_PER_SECOND / 20, "{to}: {bytes}");
        assert!(*bytes >= most * 9 / 10, "{to}: {bytes}");
    }
    let (least, most) = (shown.values().min(), shown.values().max());
    assert!(least.unwrap() * 10 >= most.unwrap() * 9, "{shown:?}");
    assert!(first_served.len() > 5, "{first_served:?}");
}

/// A client draws an entity without a stop when its states are at most 4 ticks apart, even if one is lost.
#[test]
fn a_crowd_too_large_for_one_round_takes_turns_and_nobody_waits_long() {
    let mut run = run();
    run.join(1, 1);
    let world = crowd(1000, 25);
    let mut last = BTreeMap::new();
    for tick in 100..140 {
        let session = run.sessions[&1];
        run.input(address(1), session, tick);
        let shown = ids(&run.tick(u64::from(tick), world.clone()), address(1));
        assert!(shown.len() < 500, "{} in one round", shown.len());
        assert_eq!(shown[0], 1, "its own entity first, in every round");
        for id in shown {
            let before = last.insert(id, tick);
            assert!(
                before.is_none_or(|before| tick - before <= 4),
                "{id} waited from {before:?} to {tick}"
            );
        }
    }
    assert_eq!(last.len(), 1000);
    assert!(last.values().all(|&tick| tick >= 136), "{last:?}");
}

/// Beyond what the turns can show, the nearest win. Spreading everyone thinner would make all of them stutter.
#[test]
fn of_a_crowd_too_large_for_its_turns_a_player_sees_the_nearest() {
    let mut run = run();
    run.join(1, 1);
    let world: Vec<ZoneEntity> = (1..=5000_u16)
        .map(|id| entity(u64::from(id), f32::from(id) * 0.05, 0.0))
        .collect();
    let mut last = BTreeMap::new();
    let mut one_round = 0;
    for tick in 100..140 {
        let session = run.sessions[&1];
        run.input(address(1), session, tick);
        let shown = ids(&run.tick(u64::from(tick), world.clone()), address(1));
        one_round = one_round.max(shown.len());
        // It takes a few rounds to know how many fit.
        for id in shown.into_iter().filter(|_| tick >= 110) {
            last.insert(id, tick);
        }
    }
    let farthest = usize::try_from(*last.keys().max().unwrap()).unwrap();
    assert_eq!(last.len(), farthest, "someone nearer is missing");
    assert!(
        farthest > one_round * 3,
        "{farthest}, {one_round} in one round"
    );
    // Never in a round that comes back too late for a client, which forgets after 10 ticks.
    assert!(last.values().all(|&tick| tick >= 134), "{last:?}");
}

/// Entities that walk, far from the origin and with long IDs, as in a real world. Player 1 stands among them.
fn walking_crowd(count: u64) -> Vec<ZoneEntity> {
    let mut world = crowd(count, 40);
    for one in &mut world {
        one.state.id = EntityId(1_000_000 + one.state.id.0);
        let Vec3 { x, y, .. } = one.state.position;
        one.state.position = Vec3::new(x + 2000.0, y + 2000.0, 30.0);
        one.state.velocity = Vec3::new(1.2, -0.7, 0.0);
        one.state.heading = 2.0;
    }
    world
}

/// For each entity, the ticks at which it was sent to player 1, in a world that `at` gives for each tick.
fn sent_at(ticks: u32, at: impl Fn(u32) -> Vec<ZoneEntity>) -> BTreeMap<u64, Vec<u32>> {
    let mut run = run();
    run.join(1, 1_000_500);
    let mut sent: BTreeMap<u64, Vec<u32>> = BTreeMap::new();
    for tick in 1000..1000 + ticks {
        let session = run.sessions[&1];
        run.input(address(1), session, tick);
        for id in ids(&run.tick(u64::from(tick), at(tick)), address(1)) {
            sent.entry(id).or_default().push(tick);
        }
    }
    sent
}

fn longest_wait(ticks: &[u32]) -> u32 {
    let waits = ticks.windows(2).map(|two| two[1] - two[0]);
    waits.max().unwrap_or(0)
}

/// Those who stand still far away take fewer bytes, which says nothing about the ones that the player sees.
#[test]
fn nobody_in_a_crowd_waits_more_than_4_ticks_whoever_else_is_in_the_world() {
    for idle in [0, 10_000_u64] {
        let mut world = walking_crowd(2500);
        world.extend((1..=idle).map(|id| {
            let mut one = entity(id, -3000.0, 0.0);
            one.state.velocity = Vec3::default();
            one
        }));
        let sent = sent_at(60, |_| world.clone());
        // Without the first round, when the gateway does not know yet how many fit.
        let late: Vec<_> = sent
            .iter()
            .filter(|(_, ticks)| longest_wait(&ticks[1..]) > 4)
            .collect();
        assert!(
            late.is_empty(),
            "{idle} idle: {} wait: {late:?}",
            late.len()
        );
        let regular = sent.values().filter(|ticks| ticks.len() > 10).count();
        assert!(regular > 850, "{idle} idle: only {regular} are shown");
    }
}

/// A datagram of the zone that is lost takes its entities out of one round. They keep their place in the queue.
#[test]
fn who_misses_a_round_does_not_go_before_those_who_have_waited_longer() {
    let missed = 1020;
    let world = walking_crowd(800);
    let sent = sent_at(30, |tick| {
        let mut world = world.clone();
        world.retain(|one| tick != missed || one.state.id.0 % 10 != 0);
        world
    });
    // When each was last sent before the round after, and whether it was in that round.
    let next = missed + 1;
    let (went, stayed): (Vec<_>, Vec<_>) = sent
        .values()
        .map(|ticks| {
            let before = ticks.iter().rfind(|&&tick| tick < next).copied();
            (before, ticks.contains(&next))
        })
        .filter(|(before, _)| *before != Some(missed))
        .partition(|&(_, went)| went);
    let latest = went.iter().map(|one| one.0).max();
    let earliest = stayed.iter().map(|one| one.0).min();
    // The player itself is in every round.
    assert!(
        earliest >= latest,
        "{earliest:?} waits, {latest:?} was sent"
    );
    assert!(sent.values().all(|ticks| longest_wait(ticks) <= 5));
}

#[test]
fn a_player_without_an_entity_learns_the_tick_of_the_zone() {
    let mut run = run();
    run.join(1, 1);
    let nothing = |tick| ToClient::State {
        tick: Tick(tick),
        applied: None,
        shot: ShotNumber(0),
        entities: Vec::new(),
        placed: None,
    };
    run.heard();
    run.pass(Duration::from_millis(200));
    assert_eq!(run.heard_by(address(1)), [ToClient::Alive], "no zone yet");
    let round = run.tick(100, Vec::new());
    assert_eq!(round, [(address(1), nothing(100))]);
    let round = run.tick(101, vec![entity(2, 0.0, 0.0)]);
    assert_eq!(round, [(address(1), nothing(101))]);
    // The same tick again is not news.
    assert_eq!(run.tick(101, Vec::new()), []);
}

#[test]
fn something_arrives_every_200_ms_and_a_silent_zone_disconnects_nobody() {
    let mut run = run();
    let session = run.join(1, 1);
    let welcomed_only = run.welcome(address(2), 1, 2);
    run.tick(100, vec![entity(1, 0.0, 0.0)]);
    // The zone says nothing for much longer than it takes to forget a silent client.
    let mut last = BTreeMap::from([(address(1), run.now), (address(2), run.now)]);
    for step in 0..2000_u32 {
        run.players.sent.clear();
        if step % 5 == 0 {
            run.input(address(1), session, step + 2);
            run.input(address(2), welcomed_only, step + 2);
        }
        run.pass(10 * MS);
        for (to, message) in run.heard() {
            assert_eq!(message, ToClient::Alive);
            last.insert(to, run.now);
        }
        for (who, at) in &last {
            assert!(
                run.now.saturating_sub(*at) <= 200 * MS,
                "{who} at step {step}"
            );
        }
    }
    assert_eq!(run.gateway.players(), 2);
}

#[test]
fn late_and_split_states_never_send_a_player_back_in_time() {
    let mut run = run();
    run.join(1, 1);
    let at = |x| vec![entity(1, 0.0, 0.0), entity(2, x, 0.0)];
    let round = run.tick(100, at(1.0));
    assert_eq!(seen(&round, address(1)), [(1, 100), (2, 100)]);
    let round = run.tick(102, at(3.0));
    assert_eq!(seen(&round, address(1)), [(1, 102), (2, 102)]);
    // The states of tick 101 come late, and those of tick 102 come again.
    assert!(seen(&run.tick(101, at(2.0)), address(1)).is_empty());
    assert!(seen(&run.tick(102, at(3.0)), address(1)).is_empty());

    // Half of tick 103 is lost: the other half is sent, and the next tick has both again.
    let round = run.tick(103, vec![entity(1, 0.0, 0.0)]);
    assert_eq!(seen(&round, address(1)), [(1, 103)]);
    let round = run.tick(104, at(5.0));
    assert_eq!(seen(&round, address(1)), [(1, 104), (2, 104)]);

    // Entity 2 leaves. A datagram from long ago that names it, and one never heard of, says nothing.
    for tick in 105..130 {
        run.tick(tick, vec![entity(1, 0.0, 0.0)]);
    }
    let mut old = at(1.0);
    old.push(entity(3, 1.0, 1.0));
    assert!(seen(&run.tick(120, old), address(1)).is_empty());
}

/// The datagrams of one tick can be further apart than the gateway waits. What is left goes in the next round, under
/// its own tick.
#[test]
fn a_datagram_that_is_a_round_late_keeps_its_tick() {
    let mut run = run();
    run.join(1, 1);
    run.tick(100, vec![entity(1, 0.0, 0.0), entity(2, 1.0, 0.0)]);
    run.states(101, vec![entity(1, 0.0, 0.0)]);
    run.pass(20 * MS);
    run.heard();
    run.states(101, vec![entity(2, 1.0, 0.0)]);
    let round = run.tick(102, vec![entity(1, 0.0, 0.0)]);
    assert_eq!(seen(&round, address(1)), [(1, 102), (2, 101)]);
}

#[test]
fn what_is_forgotten_stays_so_and_nothing_grows_without_end() {
    let mut run = run_with(3, 1);
    let session = run.join(1, 1);
    run.join(2, 2);
    run.join(3, 3);
    let cookie = run.cookie(address(4), 1, 4);
    assert_eq!(
        run.hello(address(4), 1, 4, Some(cookie)),
        ToClient::Refused {
            nonce: 1,
            reason: Refusal::Full
        }
    );
    let third = run.sessions[&3];
    run.send(address(3), &FromClient::Bye { session: third }.encode());
    assert_eq!(run.gateway.players(), 2);

    // Player 1 keeps talking, player 2 does not.
    for sequence in 0..6 {
        run.pass(SILENCE / 5);
        run.input(address(1), session, sequence + 2);
    }
    assert_eq!(run.gateway.players(), 1);

    // One socket with many hellos takes one place, not all of them.
    for nonce in 0..100 {
        run.welcome(address(5), nonce, 5);
    }
    assert_eq!(run.gateway.players(), 2);

    for tick in 0..100 {
        run.states(tick * 10, vec![entity(1000 + tick, 0.0, 0.0)]);
        run.pass(50 * MS);
    }
    assert!(run.gateway.entities() <= 3, "{}", run.gateway.entities());
}

/// A flood that never ends must not keep the gateway from the rest of its work.
#[test]
fn a_flood_of_hellos_does_not_stop_the_states() {
    let mut run = run();
    run.join(1, 1);
    let hello = FromClient::Hello {
        version: VERSION,
        nonce: 3,
        entity: EntityId(9),
        cookie: None,
    };
    run.players.flood = Some((address(9), hello.encode()));
    let states = FromZone::States {
        tick: Tick(100),
        states: vec![entity(1, 0.0, 0.0)],
    };
    for datagram in states.encode() {
        run.zone.arriving.push_back((zone_address(), datagram));
    }
    let mut got = false;
    for _ in 0..3 {
        run.players.sent.clear();
        run.now += 50 * MS;
        run.gateway.step(run.now, &mut run.players, &mut run.zone);
        got |= run.players.sent.iter().any(|(to, _)| *to == address(1));
    }
    assert!(got);
    assert_eq!(run.gateway.players(), 1);
}

/// A round for many players takes longer than a socket can hold what keeps coming in.
#[test]
fn what_arrives_while_a_round_is_sent_is_not_lost() {
    let mut run = run_with(200, 1);
    for n in 1..=200 {
        run.join(n, u64::from(n));
    }
    run.inputs();
    for n in 1..=200 {
        let input = FromClient::Input {
            session: run.sessions[&n],
            sequence: Sequence(2),
            seen: Tick(1),
            wish: Wish::STAY,
            shots: Shots::NONE,
            board: None,
            motion: None,
        };
        run.players.coming.push_back((address(n), input.encode()));
    }
    run.players.holds = Some(50);
    run.states(100, crowd(200, 14));
    run.now += 50 * MS;
    run.gateway.step(run.now, &mut run.players, &mut run.zone);
    run.gateway.step(run.now, &mut run.players, &mut run.zone);
    assert_eq!(run.inputs().len(), 200);
}

#[test]
fn only_the_zone_server_speaks_for_the_zone() {
    let mut run = run();
    run.join(1, 1);
    let states = FromZone::States {
        tick: Tick(100),
        states: vec![entity(1, 0.0, 0.0)],
    };
    let [datagram] = &states.encode()[..] else {
        panic!("one datagram")
    };
    run.zone.arriving.push_back((address(1), datagram.clone()));
    run.players
        .arriving
        .push_back((address(1), datagram.clone()));
    run.gateway.step(run.now, &mut run.players, &mut run.zone);
    assert_eq!(run.gateway.entities(), 0);
}

#[test]
fn input_goes_to_the_zone_that_has_the_entity_and_to_all_when_none_shows_it() {
    let mut run = run_between(vec![zone_address(), next_door()], 100, 1);
    let session = run.join(1, 1);
    assert_eq!(run.asked(), [zone_address(), next_door()]);

    run.tick(100, vec![entity(1, 0.0, 0.0)]);
    run.input(address(1), session, 2);
    assert_eq!(run.asked(), [zone_address()]);

    // It crosses. What the first zone still says of it comes late.
    run.states_of(next_door(), 103, vec![entity(1, 1.0, 0.0)]);
    run.states(102, vec![entity(1, 0.0, 0.0)]);
    run.input(address(1), session, 3);
    assert_eq!(run.asked(), [next_door()]);

    // The server next door dies, and the other goes on without the entity.
    for tick in 104..130 {
        run.tick(tick, Vec::new());
    }
    run.input(address(1), session, 4);
    assert_eq!(run.asked(), [zone_address(), next_door()]);
}

/// Each datagram costs the zone server more than the input in it.
#[test]
fn the_inputs_that_come_together_leave_together_and_in_order() {
    let mut run = run();
    let sessions: Vec<Session> = (1..=20).map(|n| run.join(n, u64::from(n))).collect();
    run.zone.sent.clear();
    for sequence in 2..=3 {
        for (n, &session) in (1..).zip(&sessions) {
            let input = FromClient::Input {
                session,
                sequence: Sequence(sequence),
                seen: Tick(1),
                wish: Wish::STAY,
                shots: Shots::NONE,
                board: None,
                motion: None,
            };
            run.players.arriving.push_back((address(n), input.encode()));
        }
    }
    run.gateway.step(run.now, &mut run.players, &mut run.zone);
    assert_eq!(run.zone.sent.len(), 1);
    let sent: Vec<(EntityId, Sequence)> = run
        .inputs()
        .iter()
        .map(|&(id, _, sequence)| (id, sequence))
        .collect();
    let came =
        (2..=3).flat_map(|sequence| (1..=20).map(move |n| (EntityId(n), Sequence(sequence))));
    assert_eq!(sent, came.collect::<Vec<_>>());
}

#[test]
fn a_player_sees_both_sides_of_a_border_and_nobody_twice() {
    let mut run = run_between(vec![zone_address(), next_door()], 100, 1);
    run.join(1, 1);
    // The two servers do not have the same tick at the same time, and an entity that crosses is in the states of both.
    run.states_of(
        next_door(),
        101,
        vec![entity(3, 2.0, 0.0), entity(4, 3.0, 0.0)],
    );
    let round = run.tick(
        100,
        vec![
            entity(1, 0.0, 0.0),
            entity(2, 1.0, 0.0),
            entity(3, 1.9, 0.0),
        ],
    );
    let mut seen = seen(&round, address(1));
    seen.sort_unstable();
    assert_eq!(seen, [(1, 100), (2, 100), (3, 101), (4, 101)]);
}

/// Newer ticks from next door would make the player disappear from its own screen.
#[test]
fn a_player_whose_zone_dies_sees_the_world_stand_still_until_another_server_has_it() {
    let spare = address(9);
    let mut run = run_between(vec![zone_address(), next_door(), spare], 100, 1);
    let session = run.join(1, 1);
    run.tick(100, vec![entity(1, 0.0, 0.0)]);
    let mut late = 0;
    for tick in 101..200 {
        run.players.sent.clear();
        run.states_of(next_door(), tick, vec![entity(2, 1.0, 0.0)]);
        run.input(address(1), session, u32::try_from(tick).unwrap());
        run.pass(50 * MS);
        late = late.max(
            seen(&run.heard(), address(1))
                .last()
                .map_or(0, |last| last.1),
        );
    }
    assert!(late <= 105, "the screen went on until {late}");

    run.players.sent.clear();
    run.states_of(spare, 200, vec![entity(1, 0.5, 0.0)]);
    run.states_of(next_door(), 200, vec![entity(2, 1.0, 0.0)]);
    run.pass(50 * MS);
    let mut round = seen(&run.heard(), address(1));
    round.sort_unstable();
    assert_eq!(round, [(1, 200), (2, 200)]);

    // Nobody brings it back: the player learns the tick again, and its input makes it appear.
    for tick in 201..=520 {
        run.players.sent.clear();
        run.states_of(next_door(), tick, Vec::new());
        run.input(address(1), session, u32::try_from(tick).unwrap());
        run.pass(50 * MS);
    }
    let heard = run.heard_by(address(1));
    assert!(
        heard.iter().any(|message| matches!(
            message,
            ToClient::State {
                tick: Tick(520),
                ..
            }
        )),
        "{heard:?}"
    );
}

#[test]
fn every_zone_server_is_asked_for_its_states() {
    let mut run = run_between(vec![zone_address(), next_door()], 100, 1);
    run.pass(50 * MS);
    let listens = run.zone.sent.iter().filter_map(|(to, bytes)| {
        (ToZone::decode(bytes).unwrap() == ToZone::Listen).then_some(*to)
    });
    assert_eq!(
        listens.collect::<BTreeSet<_>>(),
        BTreeSet::from([zone_address(), next_door()])
    );
}

#[test]
fn the_same_calls_give_the_same_bytes() {
    let once = || {
        let mut run = run();
        for n in 1..=10 {
            run.join(n, u64::from(n));
        }
        run.players.sent.clear();
        run.states(100, crowd(200, 14));
        run.pass(100 * MS);
        run.players.sent
    };
    assert_eq!(once(), once());
}

type Sent = Vec<(SocketAddr, Vec<u8>)>;

/// A wire that several threads may send on. It keeps the order in which they did.
struct Shared(Arc<Mutex<Sent>>);

impl Datagrams for Shared {
    fn send(&mut self, to: SocketAddr, payload: &[u8]) {
        self.0.lock().unwrap().push((to, payload.to_vec()));
    }

    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        None
    }

    fn for_another_thread(&self) -> Option<Box<dyn Datagrams + Send>> {
        Some(Box::new(Self(Arc::clone(&self.0))))
    }
}

/// Rule 23: which thread ends first changes nothing for a player.
#[test]
fn each_player_gets_the_same_datagrams_however_many_threads_send() {
    let rounds = |threads| {
        let mut run = run_with(200, threads);
        for n in 1..=200 {
            run.join(n, u64::from(n));
        }
        let mut wire = Shared(Arc::default());
        for tick in 100..110 {
            run.states(tick, crowd(600, 25));
            run.now += 50 * MS;
            run.gateway.update(run.now, &mut wire, &mut run.zone);
        }
        let mut sent: BTreeMap<SocketAddr, Vec<Vec<u8>>> = BTreeMap::new();
        for (to, datagram) in wire.0.lock().unwrap().drain(..) {
            sent.entry(to).or_default().push(datagram);
        }
        sent
    };
    let one = rounds(1);
    assert_eq!(one.len(), 200);
    for threads in [2, 7] {
        assert!(rounds(threads) == one, "{threads} threads");
    }
}

#[test]
fn what_a_player_says_of_rides_reaches_the_zone_and_placed_only_the_one_at_the_wheel() {
    let mut run = run();
    let session = run.join(1, 1);
    let motion = Motion::new(
        Tick(90),
        Vec3::new(1.5, -2.25, 0.0),
        Vec3::default(),
        0.0,
        Lean::default(),
    )
    .unwrap();
    run.zone.sent.clear();
    let input = FromClient::Input {
        session,
        sequence: Sequence(9),
        seen: Tick(95),
        wish: Wish::STAY,
        shots: Shots::NONE,
        board: Some(Board::In(EntityId(40))),
        motion: Some(motion),
    };
    run.send(address(1), &input.encode());
    let ZoneInput {
        board,
        motion: got,
        connection,
        ..
    } = inputs_of(&run.zone.sent[0].1)[0];
    assert_eq!((board, got), (Some(Board::In(EntityId(40))), Some(motion)));

    let placed = |round: &[(SocketAddr, ToClient)], of: SocketAddr| {
        round.iter().find_map(|(to, message)| match message {
            ToClient::State { placed, .. } if *to == of => Some(*placed),
            _ => None,
        })
    };
    let own = ZoneEntity {
        controlled: Some(Controlled {
            connection,
            sequence: Sequence(9),
            shot: ShotNumber(0),
            placed: Some(Tick(90)),
        }),
        ..entity(1, 0.0, 0.0)
    };
    let round = run.tick(100, vec![own]);
    assert_eq!(placed(&round, address(1)), Some(Some(Tick(90))));
    // A new connection, of which the zone has not heard yet.
    run.join(2, 1);
    let round = run.tick(101, vec![own]);
    assert_eq!(placed(&round, address(2)), Some(None));
}
