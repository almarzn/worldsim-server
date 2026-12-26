//! The client against a gateway made for the test, on a network that goes wrong.

use std::{collections::BTreeMap, net::SocketAddr, time::Duration};

use worldsim_core::{
    Board, EntityId, EntityState, Health, KindId, Lean, Motion, Shot, ShotNumber, StanceId, Tick,
    Vec3, Wish,
};
use worldsim_network::{
    Client, Connection, Datagrams, Faults, FromClient, MemoryNetwork, MemorySocket, Refusal,
    Sequence, Session, ToClient,
};

const STEP: Duration = Duration::from_millis(10);
const OWN: EntityId = EntityId(1);

const BAD: Faults = Faults {
    lost: 10,
    repeated: 10,
    longest_delay: Duration::from_millis(60),
};

fn address(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

const CLIENT: u16 = 1;
const A: u16 = 2;
const B: u16 = 3;

fn tick_at(now: Duration) -> Tick {
    Tick(u64::try_from(now.as_millis() / 50).unwrap_or(0))
}

/// Where the test puts entity `id` at `tick`, so that the position says the tick.
#[expect(clippy::cast_precision_loss, reason = "small test values")]
fn entity(id: u64, tick: Tick) -> EntityState {
    EntityState {
        id: EntityId(id),
        kind: KindId::default(),
        stance: StanceId::default(),
        health: Health::FULL,
        position: Vec3::new(tick.0 as f32 / 100.0, id as f32, 0.0),
        velocity: Vec3::default(),
        heading: 0.0,
        lean: Lean::default(),
        aboard: None,
    }
}

/// Just enough of a gateway.
struct Gateway {
    socket: MemorySocket,
    /// The session of each address, with the nonce that asked for it.
    sessions: BTreeMap<SocketAddr, (u64, Session, Option<Sequence>)>,
    /// The latest session that has sent input. All the clients of a test play the same entity.
    control: Option<Session>,
    next_session: u64,
    next_state: Duration,
    /// The entities to send at a tick. `None` sends only that the gateway lives.
    world: fn(Tick) -> Option<Vec<u64>>,
    hellos: usize,
    inputs: Vec<(Sequence, Tick, Wish)>,
    /// What the last input says of rides.
    board: Option<Board>,
    motion: Option<Motion>,
    /// What the zone would have fired, and the last number that it says so of.
    fired: Vec<Shot>,
    shot: ShotNumber,
}

impl Gateway {
    fn new(network: &MemoryNetwork, port: u16) -> Self {
        Self {
            socket: network.socket(address(port)),
            sessions: BTreeMap::new(),
            control: None,
            next_session: u64::from(port) << 32,
            next_state: Duration::ZERO,
            world: |_| Some(vec![1, 2]),
            hellos: 0,
            inputs: Vec::new(),
            board: None,
            motion: None,
            fired: Vec::new(),
            shot: ShotNumber(0),
        }
    }

    fn step(&mut self, now: Duration) {
        while let Some((from, bytes)) = self.socket.receive() {
            match FromClient::decode(&bytes).unwrap_or_else(|error| unreachable!("{error}")) {
                FromClient::Hello {
                    nonce,
                    cookie: None,
                    ..
                } => {
                    self.hellos += 1;
                    let challenge = ToClient::Challenge { nonce, cookie: 9 };
                    self.send(from, &challenge);
                }
                FromClient::Hello { nonce, .. } => {
                    self.hellos += 1;
                    let known = self.sessions.get(&from).filter(|known| known.0 == nonce);
                    let session = if let Some(known) = known {
                        known.1
                    } else {
                        self.next_session += 1;
                        let session = Session(self.next_session);
                        self.sessions.insert(from, (nonce, session, None));
                        session
                    };
                    self.send(from, &ToClient::Welcome { nonce, session });
                }
                FromClient::Input {
                    session,
                    sequence,
                    seen,
                    wish,
                    shots,
                    board,
                    motion,
                } => match self.sessions.get_mut(&from) {
                    Some(known) if known.1 == session => {
                        if self.control.is_some_and(|latest| latest.0 > session.0) {
                            self.send(from, &ToClient::Replaced { session });
                            continue;
                        }
                        self.control = Some(session);
                        known.2 = known.2.max(Some(sequence));
                        self.inputs.push((sequence, seen, wish));
                        (self.board, self.motion) = (board, motion);
                        for &shot in shots.as_slice() {
                            if shot.number > self.shot {
                                self.shot = shot.number;
                                self.fired.push(shot);
                            }
                        }
                    }
                    Some(_) | None => self.send(from, &ToClient::Gone { session }),
                },
                FromClient::Bye { .. } => {
                    self.sessions.remove(&from);
                }
            }
        }
        if now >= self.next_state {
            self.next_state = now + Duration::from_millis(50);
            let tick = tick_at(now);
            let clients: Vec<_> = self
                .sessions
                .iter()
                .map(|(&to, known)| (to, known.2))
                .collect();
            for (to, applied) in clients {
                let message = match (self.world)(tick) {
                    Some(ids) => ToClient::State {
                        tick,
                        applied,
                        shot: self.shot,
                        entities: ids.into_iter().map(|id| entity(id, tick)).collect(),
                        placed: None,
                    },
                    None => ToClient::Alive,
                };
                self.send(to, &message);
            }
        }
    }

    fn send(&mut self, to: SocketAddr, message: &ToClient) {
        for datagram in message.encode() {
            self.socket.send(to, &datagram);
        }
    }
}

struct Run {
    network: MemoryNetwork,
    now: Duration,
    client: Client,
    socket: MemorySocket,
    /// A program that died is no longer here.
    gateways: Vec<Gateway>,
}

impl Run {
    fn new(seed: u64, faults: Faults) -> Self {
        let network = MemoryNetwork::new(seed, faults);
        Self {
            client: Client::new(OWN, vec![address(A), address(B)], seed),
            socket: network.socket(address(CLIENT)),
            gateways: vec![Gateway::new(&network, A), Gateway::new(&network, B)],
            network,
            now: Duration::ZERO,
        }
    }

    fn step(&mut self) {
        self.now += STEP;
        self.network.advance(self.now);
        for gateway in &mut self.gateways {
            gateway.step(self.now);
        }
        self.client.update(self.now, &mut self.socket);
    }

    fn run_for(&mut self, duration: Duration) {
        let end = self.now + duration;
        while self.now < end {
            self.step();
        }
    }
}

fn ids(client: &Client) -> Vec<u64> {
    client.view().others().map(|seen| seen.state.id.0).collect()
}

#[test]
fn a_client_connects_sends_input_20_times_a_second_and_sees_the_world() {
    let mut run = Run::new(1, Faults::NONE);
    let wish = Wish::new(0.0, 1.0).unwrap_or_default();
    run.client.wish(wish);
    run.run_for(Duration::from_secs(1));
    let before = run.gateways[0].inputs.len();
    run.run_for(Duration::from_secs(2));

    let view = run.client.view();
    assert_eq!(view.connection(), Connection::Connected);
    assert_eq!(view.own().map(|seen| seen.state.id), Some(OWN));
    assert_eq!(ids(&run.client), [2]);
    let inputs = &run.gateways[0].inputs;
    assert_eq!(inputs.len() - before, 40);
    assert!(inputs.windows(2).all(|pair| pair[0].0 < pair[1].0));
    let &(last, seen, sent) = inputs.last().unwrap_or_else(|| unreachable!("no input"));
    assert_eq!(sent, wish);
    assert!(view.tick().0 - seen.0 <= 2);
    assert!(
        view.applied()
            .is_some_and(|applied| applied.0 + 3 >= last.0)
    );
    assert_eq!(run.gateways[1].hellos, 0);
}

#[test]
fn an_entity_that_is_no_longer_heard_of_leaves_the_view_after_half_a_second() {
    let mut run = Run::new(1, Faults::NONE);
    run.gateways[0].world = |tick| Some(if tick.0 < 40 { vec![1, 2] } else { vec![1] });
    run.run_for(Duration::from_millis(2300));
    assert_eq!(ids(&run.client), [2]);
    run.run_for(Duration::from_millis(300));
    assert_eq!(ids(&run.client), [0; 0]);
    assert!(run.client.view().own().is_some());
}

#[test]
fn a_client_whose_gateway_dies_is_served_by_the_next_one_within_2_s() {
    let mut slowest = Duration::ZERO;
    for seed in 0..500 {
        let mut run = Run::new(seed, BAD);
        run.run_for(Duration::from_secs(3));
        assert_eq!(run.client.view().connection(), Connection::Connected);
        // The gateway in use dies. On a bad network it is not always the first one.
        let (used, next) = if run.client.gateway() == Some(address(A)) {
            (0, address(B))
        } else {
            (1, address(A))
        };
        run.gateways.remove(used);
        let died = run.now;
        while !(run.client.gateway() == Some(next)
            && run.client.view().tick() > tick_at(died + Duration::from_millis(100)))
        {
            run.step();
            let waited = run.now.saturating_sub(died);
            assert!(waited < Duration::from_secs(2), "seed {seed}");
        }
        assert_eq!(run.client.view().connection(), Connection::Connected);
        slowest = slowest.max(run.now.saturating_sub(died));
    }
    // The silence that sends a client away is 1 s. It starts at the last datagram, just before the death.
    assert!(slowest > Duration::from_millis(900), "{slowest:?}");
}

#[test]
fn a_client_whose_gateway_has_nothing_to_show_stays() {
    let mut run = Run::new(3, BAD);
    run.gateways[0].world = |tick| (tick.0 < 20).then(|| vec![1, 2]);
    run.run_for(Duration::from_secs(60));
    assert!(run.client.view().tick() < Tick(20));
    assert_eq!(run.client.gateway(), Some(address(A)));
    assert_eq!(run.client.view().connection(), Connection::Connected);
    // The world stopped, and stays on screen.
    assert!(run.client.view().own().is_some());
    assert_eq!(ids(&run.client), [2]);
    assert_eq!(run.gateways[1].hellos, 0);
}

/// A new zone starts at a much later tick. Its entities come back one after the other, and the last one never does.
#[test]
fn after_a_crash_nobody_blinks_and_who_does_not_come_back_leaves() {
    let mut run = Run::new(1, Faults::NONE);
    run.gateways[0].world = |tick| match tick.0 {
        ..40 => Some((1..=7).collect()),
        40..200 => None,
        _ => Some((1..=6).filter(|id| tick.0 > 200 + id).collect()),
    };
    run.run_for(Duration::from_secs(1));
    let all = [2, 3, 4, 5, 6, 7];
    while tick_at(run.now) < Tick(205) {
        run.step();
        assert_eq!(ids(&run.client), all, "{:?}", run.now);
    }
    run.run_for(Duration::from_millis(400));
    while tick_at(run.now) < Tick(300) {
        run.step();
        assert_eq!(ids(&run.client), all[..5], "{:?}", run.now);
        assert!(run.client.view().own().is_some());
    }
}

#[test]
fn a_client_says_hello_again_after_gone() {
    let mut run = Run::new(1, Faults::NONE);
    run.run_for(Duration::from_secs(1));
    let hellos = run.gateways[0].hellos;
    run.gateways[0].sessions.clear();
    run.run_for(Duration::from_millis(200));
    assert_eq!(run.gateways[0].hellos, hellos + 2);
    assert_eq!(run.gateways[0].sessions.len(), 1);
    assert_eq!(run.client.view().connection(), Connection::Connected);
    assert_eq!(run.gateways[1].hellos, 0);
}

/// Where the test aims with its shot `n`.
#[expect(clippy::cast_precision_loss, reason = "small test values")]
fn target(n: u32) -> Vec3 {
    Vec3::new(n as f32, 0.0, 1.0)
}

#[test]
fn every_shot_arrives_once_and_in_order_on_a_bad_network() {
    for seed in 0..100 {
        let mut run = Run::new(seed, BAD);
        run.run_for(Duration::from_secs(3));
        let gateway = usize::from(run.client.gateway() == Some(address(B)));
        let mut seen = Vec::new();
        for n in 1..=20 {
            let tick = run.client.view().tick();
            seen.push(tick);
            let number = run.client.shoot(tick, target(n));
            assert_eq!(number, Some(ShotNumber(n)), "seed {seed}");
            run.run_for(Duration::from_millis(250));
        }
        run.run_for(Duration::from_secs(1));
        let fired = &run.gateways[gateway].fired;
        let got: Vec<_> = fired.iter().map(|shot| (shot.at, shot.seen)).collect();
        let sent: Vec<_> = (1..=20).map(target).zip(seen).collect();
        assert_eq!(got, sent, "seed {seed}");
        assert_eq!(run.client.view().shot(), ShotNumber(20));
    }
}

#[test]
fn a_client_numbers_its_shots_above_those_of_another_device() {
    let mut run = Run::new(1, Faults::NONE);
    assert_eq!(run.client.shoot(Tick(0), target(1)), None, "not connected");
    run.gateways[0].shot = ShotNumber(41);
    run.run_for(Duration::from_secs(1));
    // Nobody aims at a tick that is still to come.
    let shot = run.client.shoot(Tick(u64::MAX), target(1));
    assert_eq!(shot, Some(ShotNumber(42)));
    let newest = run.client.view().tick();
    run.run_for(Duration::from_millis(200));
    assert_eq!(run.gateways[0].fired[0].seen, newest);
}

#[test]
fn shots_wait_for_an_answer_up_to_a_limit() {
    let mut run = Run::new(1, Faults::NONE);
    run.run_for(Duration::from_secs(1));
    let shots: Vec<_> = (1..=10)
        .map(|n| run.client.shoot(Tick(1), target(n)))
        .collect();
    assert_eq!(shots.iter().flatten().count(), 8);
    assert_eq!(shots[8..], [None, None]);
    run.run_for(Duration::from_millis(200));
    // The refused ones took no number.
    assert_eq!(run.client.shoot(Tick(1), target(11)), Some(ShotNumber(9)));
}

#[test]
fn a_client_that_leaves_says_goodbye() {
    let mut run = Run::new(1, Faults::NONE);
    run.run_for(Duration::from_secs(1));
    run.client.leave(&mut run.socket);
    run.network.advance(run.now + STEP);
    run.gateways[0].step(run.now);
    assert!(run.gateways[0].sessions.is_empty());
}

#[test]
fn a_replaced_client_forgets_the_shots_that_wait() {
    let mut run = Run::new(1, Faults::NONE);
    run.run_for(Duration::from_secs(1));
    let ours = run.gateways[0].control;
    run.gateways[0].control = Some(Session(u64::MAX));
    run.client.shoot(Tick(1), target(1));
    run.run_for(Duration::from_millis(200));
    assert_eq!(run.client.view().connection(), Connection::Replaced);
    assert_eq!(run.client.shoot(Tick(1), target(2)), None);
    run.gateways[0].control = ours;
    run.client.take_back();
    run.run_for(Duration::from_secs(1));
    assert_eq!(run.client.view().connection(), Connection::Connected);
    assert_eq!(run.gateways[0].fired, []);
}

#[test]
fn a_client_that_takes_control_back_fires_only_once_it_knows_the_shots_of_the_other_device() {
    let mut run = Run::new(1, Faults::NONE);
    run.run_for(Duration::from_secs(1));
    let ours = run.gateways[0].control;
    run.gateways[0].control = Some(Session(u64::MAX));
    run.run_for(Duration::from_millis(200));
    assert_eq!(run.client.view().connection(), Connection::Replaced);
    run.gateways[0].shot = ShotNumber(5);
    run.gateways[0].control = ours;
    run.client.take_back();
    let mut refused = 0;
    let number = loop {
        run.step();
        if run.client.view().connection() == Connection::Connected {
            match run.client.shoot(Tick(u64::MAX), target(1)) {
                Some(number) => break number,
                None => refused += 1,
            }
        }
        assert!(refused < 100, "it never fires again");
    };
    assert_eq!(number, ShotNumber(6));
    run.run_for(Duration::from_millis(200));
    assert_eq!(run.gateways[0].fired.len(), 1);
}

/// Two devices of one player. `run.client` is the first one.
struct TwoDevices {
    run: Run,
    other: Client,
    other_socket: MemorySocket,
}

const OTHER: u16 = 4;

impl TwoDevices {
    fn new(seed: u64) -> Self {
        let run = Run::new(seed, BAD);
        Self {
            other: Client::new(OWN, vec![address(A), address(B)], seed + 1000),
            other_socket: run.network.socket(address(OTHER)),
            run,
        }
    }

    fn run_for(&mut self, duration: Duration) {
        let end = self.run.now + duration;
        while self.run.now < end {
            self.run.step();
            self.other.update(self.run.now, &mut self.other_socket);
        }
    }

    fn connections(&self) -> [Connection; 2] {
        [&self.run.client, &self.other].map(|client| client.view().connection())
    }
}

#[test]
fn of_two_devices_of_one_entity_one_ends_up_in_control_and_stays() {
    use Connection::{Connected, Replaced};
    for seed in 0..50 {
        let mut two = TwoDevices::new(seed);
        two.run_for(Duration::from_secs(5));
        let settled = two.connections();
        assert!(
            settled == [Connected, Replaced] || settled == [Replaced, Connected],
            "seed {seed}: {settled:?}"
        );
        let hellos = two.run.gateways[0].hellos;
        for _ in 0..100 {
            two.run_for(Duration::from_millis(100));
            assert_eq!(two.connections(), settled, "seed {seed}");
        }
        assert_eq!(two.run.gateways[0].hellos, hellos, "seed {seed}");

        // The one put out takes control back, and only then.
        if settled[0] == Replaced {
            two.run.client.take_back();
        } else {
            two.other.take_back();
        }
        two.run_for(Duration::from_secs(5));
        let back = [settled[1], settled[0]];
        assert_eq!(two.connections(), back, "seed {seed}");
        two.run_for(Duration::from_secs(5));
        assert_eq!(two.connections(), back, "seed {seed}");
    }
}

#[test]
fn a_replaced_client_does_not_take_another_gateway_however_long_it_hears_nothing() {
    let mut two = TwoDevices::new(1);
    two.run_for(Duration::from_secs(5));
    let settled = two.connections();
    assert!(settled.contains(&Connection::Replaced), "{settled:?}");
    let first_is_out = settled[0] == Connection::Replaced;
    two.run.gateways.remove(0);
    two.run_for(Duration::from_secs(10));
    // The one in control takes the other gateway. The one put out stays where it is.
    assert_eq!(two.connections(), settled);
    let (out, playing) = if first_is_out {
        (&two.run.client, &two.other)
    } else {
        (&two.other, &two.run.client)
    };
    assert_eq!(out.gateway(), Some(address(A)));
    assert_eq!(playing.gateway(), Some(address(B)));
}

#[test]
fn take_back_does_nothing_to_a_client_that_was_not_replaced() {
    let mut run = Run::new(1, Faults::NONE);
    run.run_for(Duration::from_secs(1));
    let hellos = run.gateways[0].hellos;
    run.client.take_back();
    run.run_for(Duration::from_secs(1));
    assert_eq!(run.gateways[0].hellos, hellos);
    assert_eq!(run.client.view().connection(), Connection::Connected);
}

/// A gateway played by hand: what the client sends it, and what it answers.
struct Hand(MemorySocket);

impl Hand {
    fn hello(&mut self) -> Option<(u64, Option<u64>)> {
        let mut last = None;
        while let Some((_, bytes)) = self.0.receive() {
            if let Ok(FromClient::Hello { nonce, cookie, .. }) = FromClient::decode(&bytes) {
                last = Some((nonce, cookie));
            }
        }
        last
    }

    fn say(&mut self, message: &ToClient) {
        self.0.send(address(CLIENT), &message.encode()[0]);
    }
}

struct ByHand {
    network: MemoryNetwork,
    now: Duration,
    client: Client,
    socket: MemorySocket,
    a: Hand,
    b: Hand,
}

impl ByHand {
    fn new() -> Self {
        let network = MemoryNetwork::new(1, Faults::NONE);
        Self {
            client: Client::new(OWN, vec![address(A), address(B)], 1),
            socket: network.socket(address(CLIENT)),
            a: Hand(network.socket(address(A))),
            b: Hand(network.socket(address(B))),
            network,
            now: Duration::ZERO,
        }
    }

    /// The client sends, or reads what was sent to it, after `wait`.
    fn after(&mut self, wait: Duration) {
        self.now += wait;
        self.network.advance(self.now);
        self.client.update(self.now, &mut self.socket);
        self.network.advance(self.now);
    }
}

#[test]
fn a_late_answer_to_an_earlier_hello_changes_nothing() {
    let mut run = ByHand::new();
    run.after(Duration::ZERO);
    let (first, _) = run
        .a
        .hello()
        .unwrap_or_else(|| unreachable!("no hello to A"));
    run.after(Duration::from_secs(1));
    let (second, _) = run
        .b
        .hello()
        .unwrap_or_else(|| unreachable!("no hello to B"));
    assert_ne!(first, second);

    run.after(Duration::from_millis(900));
    for late in [
        ToClient::Challenge {
            nonce: first,
            cookie: 5,
        },
        ToClient::Welcome {
            nonce: first,
            session: Session(1),
        },
        ToClient::Refused {
            nonce: first,
            reason: Refusal::Full,
        },
    ] {
        // From the gateway it asked, and from the one in use.
        run.a.say(&late);
        run.b.say(&late);
    }
    run.network.advance(run.now);
    run.b.hello();
    run.after(Duration::ZERO);
    assert_eq!(run.client.view().connection(), Connection::Connecting);
    assert_eq!(run.b.hello(), None);
    // The late answers did not count as hearing B: 1 s after it was taken, the client leaves it.
    run.after(Duration::from_millis(100));
    let (third, cookie) = run
        .a
        .hello()
        .unwrap_or_else(|| unreachable!("still with B"));
    assert_ne!(third, second);
    assert_eq!(cookie, None);
}

#[test]
fn a_late_gone_for_an_earlier_session_changes_nothing() {
    let mut run = ByHand::new();
    run.after(Duration::ZERO);
    let welcome = |run: &mut ByHand, session| {
        let (nonce, _) = run.a.hello().unwrap_or_else(|| unreachable!("no hello"));
        run.a.say(&ToClient::Welcome { nonce, session });
        run.after(STEP);
    };
    welcome(&mut run, Session(1));
    run.a.say(&ToClient::Gone {
        session: Session(1),
    });
    run.after(STEP);
    welcome(&mut run, Session(2));
    run.a.say(&ToClient::Gone {
        session: Session(1),
    });
    run.after(STEP);
    assert_eq!(run.client.view().connection(), Connection::Connected);
    assert_eq!(run.a.hello(), None);
}

#[test]
fn a_replaced_for_an_earlier_session_changes_nothing() {
    let mut run = ByHand::new();
    run.after(Duration::ZERO);
    let (nonce, _) = run.a.hello().unwrap_or_else(|| unreachable!("no hello"));
    run.a.say(&ToClient::Welcome {
        nonce,
        session: Session(2),
    });
    run.after(STEP);
    run.a.say(&ToClient::Replaced {
        session: Session(1),
    });
    run.after(STEP);
    assert_eq!(run.client.view().connection(), Connection::Connected);
    run.a.say(&ToClient::Replaced {
        session: Session(2),
    });
    run.after(STEP);
    assert_eq!(run.client.view().connection(), Connection::Replaced);
}

#[test]
fn a_refused_client_shows_why_and_tries_the_next_gateway() {
    let mut run = ByHand::new();
    run.after(Duration::ZERO);
    let (nonce, _) = run.a.hello().unwrap_or_else(|| unreachable!("no hello"));
    run.after(Duration::from_millis(500));
    run.a.say(&ToClient::Refused {
        nonce,
        reason: Refusal::Full,
    });
    run.after(STEP);
    assert_eq!(
        run.client.view().connection(),
        Connection::Refused(Refusal::Full)
    );
    run.after(Duration::from_millis(500));
    assert!(run.b.hello().is_some());
}

/// 60 entities, more than one datagram holds. Each is away from time to time, for longer than the view keeps it. The
/// zone dies twice, for a short time and for longer than a state can be late.
fn coming_and_going(tick: Tick) -> Option<Vec<u64>> {
    let dead = (100..115).contains(&tick.0) || (220..260).contains(&tick.0);
    (!dead).then(|| {
        (1..=60)
            .filter(|id| (tick.0 + id * 7) % (50 + id) < 30)
            .collect()
    })
}

#[test]
fn the_view_of_an_entity_never_goes_back_in_time() {
    let faults = Faults {
        lost: 20,
        repeated: 20,
        longest_delay: Duration::from_millis(1500),
    };
    let mut returns = 0;
    let mut watched = 0;
    for seed in 0..200 {
        let mut run = Run::new(seed, faults);
        for gateway in &mut run.gateways {
            gateway.world = coming_and_going;
        }
        // The newest tick seen of each entity, and whether it is in the view.
        let mut seen: BTreeMap<EntityId, (Tick, bool)> = BTreeMap::new();
        let mut newest = Tick(0);
        for step in 0..2000 {
            run.step();
            if step == 800 {
                // It restarts without its sessions.
                run.gateways[0].sessions.clear();
            }
            if step == 1400 {
                run.gateways.remove(0);
            }
            let view = run.client.view();
            assert!(view.tick() >= newest, "seed {seed}");
            newest = view.tick();
            for (_, away) in seen.values_mut() {
                *away = true;
            }
            for sighting in view.own().into_iter().chain(view.others()) {
                let id = sighting.state.id;
                if let Some(&(before, _)) = seen.get(&id) {
                    assert!(
                        sighting.tick >= before,
                        "seed {seed}, {id:?}: {before:?} then {:?}",
                        sighting.tick
                    );
                }
                // The position is the one of the tick that the view says.
                let x = f64::from(sighting.state.position.x) * 100.0;
                #[expect(clippy::cast_precision_loss, reason = "small test values")]
                let expected = sighting.tick.0 as f64;
                assert!((x - expected).abs() < 0.5, "seed {seed}");
                if seen
                    .insert(id, (sighting.tick, false))
                    .is_some_and(|it| it.1)
                {
                    returns += 1;
                }
            }
        }
        // With delays this long, a handshake can fail for a while, or for good.
        watched += usize::from(newest.0 > 200);
    }
    assert!(watched > 190, "{watched}");
    // The run did take entities out of the view and back.
    assert!(returns > 1000, "{returns}");
}

const RIDE: EntityId = EntityId(9);

impl Run {
    /// Connects to a gateway that shows nothing by itself.
    fn quiet() -> Self {
        let mut run = Self::new(1, Faults::NONE);
        run.gateways[0].world = |_| None;
        run.run_for(Duration::from_millis(300));
        run
    }

    /// The gateway sends this state, and the client has the time to answer it.
    fn state(&mut self, tick: u64, placed: Option<u64>, entities: Vec<EntityState>) {
        let message = ToClient::State {
            tick: Tick(tick),
            applied: None,
            shot: ShotNumber(0),
            placed: placed.map(Tick),
            entities,
        };
        self.gateways[0].send(address(CLIENT), &message);
        self.run_for(Duration::from_millis(100));
    }

    /// The tick of the ride that is driven, and `placed`.
    fn driving(&self) -> Option<(u64, u64)> {
        let driving = self.client.view().driving()?;
        assert_eq!(driving.ride.state.id, RIDE);
        Some((driving.ride.tick.0, driving.placed.0))
    }
}

fn own_aboard(tick: u64) -> EntityState {
    EntityState {
        aboard: Some(RIDE),
        ..entity(OWN.0, Tick(tick))
    }
}

fn the_ride(tick: u64) -> EntityState {
    entity(RIDE.0, Tick(tick))
}

fn motion(placed: u64) -> Motion {
    let motion = Motion::new(
        Tick(placed),
        Vec3::default(),
        Vec3::default(),
        0.0,
        Lean::default(),
    );
    motion.unwrap_or_else(|| unreachable!("finite"))
}

#[test]
fn a_client_that_hears_placed_before_the_state_of_the_ride_does_not_drive_from_an_older_one() {
    let mut run = Run::quiet();
    run.client.board(Some(RIDE));
    run.state(100, Some(100), vec![own_aboard(100), the_ride(100)]);
    assert_eq!(run.driving(), Some((100, 100)));
    run.client.drive(motion(100));
    run.run_for(Duration::from_millis(100));
    assert_eq!(run.gateways[0].motion, Some(motion(100)));

    // A correction, in a datagram that does not have the ride.
    run.state(120, Some(120), vec![own_aboard(120)]);
    assert_eq!(run.driving(), None);
    assert_eq!(run.gateways[0].motion, None);
    // Neither what starts from before nor what claims to start from the correction goes out.
    run.client.drive(motion(120));
    run.run_for(Duration::from_millis(100));
    assert_eq!(run.gateways[0].motion, None);

    run.state(121, Some(120), vec![own_aboard(121), the_ride(121)]);
    assert_eq!(run.driving(), Some((121, 120)));
    assert_eq!(run.gateways[0].motion, Some(motion(120)));
    run.client.drive(motion(100));
    run.run_for(Duration::from_millis(100));
    assert_eq!(run.gateways[0].motion, None);

    // Out of the ride.
    run.state(130, None, vec![entity(OWN.0, Tick(130)), the_ride(130)]);
    assert_eq!(run.driving(), None);
}

#[test]
fn a_client_only_says_where_it_wants_to_be_once_the_player_did() {
    let mut run = Run::quiet();
    run.state(100, None, vec![own_aboard(100)]);
    assert_eq!(run.gateways[0].board, None);
    run.client.board(None);
    run.state(101, None, vec![own_aboard(101)]);
    assert_eq!(run.gateways[0].board, Some(Board::OnFoot));
    run.client.board(Some(RIDE));
    run.state(102, None, vec![own_aboard(102)]);
    assert_eq!(run.gateways[0].board, Some(Board::In(RIDE)));

    // Another device has played in between, and may have got into another ride.
    let session = run.gateways[0].control.unwrap_or(Session(0));
    run.gateways[0].send(address(CLIENT), &ToClient::Replaced { session });
    run.run_for(Duration::from_millis(100));
    assert_eq!(run.client.view().connection(), Connection::Replaced);
    run.client.take_back();
    run.run_for(Duration::from_millis(300));
    assert_eq!(run.gateways[0].board, None);
}

#[test]
fn a_player_who_was_put_out_does_not_ask_to_get_back_in() {
    let mut run = Run::quiet();
    run.client.board(Some(RIDE));
    // Not in it yet: it goes on asking.
    run.state(100, None, vec![entity(OWN.0, Tick(100))]);
    assert_eq!(run.gateways[0].board, Some(Board::In(RIDE)));
    run.state(101, Some(101), vec![own_aboard(101)]);
    assert_eq!(run.gateways[0].board, Some(Board::In(RIDE)));
    run.state(102, None, vec![entity(OWN.0, Tick(102))]);
    assert_eq!(run.gateways[0].board, Some(Board::OnFoot));
}
