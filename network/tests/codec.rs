//! What goes on the wire comes back, stays small, and nothing else gets out of a decoder.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use prost::Message;
use worldsim_core::{
    Board, EntityId, EntityState, Health, KindId, Lean, Motion, Shot, ShotNumber, Shots, StanceId,
    Tick, Vec3, Wish,
};
use worldsim_network::{
    ConnectionId, Controlled, DecodeError, EncodedEntity, FromClient, FromZone, HELLO_SIZE,
    MAX_COORDINATE, MAX_DATAGRAM, MAX_ENTITY_BYTES, MAX_SPEED, MAX_TICK, Refusal, Sequence,
    Session, ToClient, ToZone, ZoneEntity, ZoneInput, encode_state,
};

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    fn below(&mut self, limit: usize) -> usize {
        usize::try_from(self.next() % limit as u64).unwrap_or(0)
    }

    /// Between `-most` and `most`.
    #[expect(clippy::cast_precision_loss, reason = "test values")]
    fn within(&mut self, most: f32) -> f32 {
        ((self.next() % 2_000_001) as f32 / 1_000_000.0 - 1.0) * most
    }

    /// 0 half of the time.
    fn small(&mut self) -> u16 {
        let value = u16::try_from(self.next() >> 48).unwrap_or(0);
        if value.is_multiple_of(2) { 0 } else { value }
    }

    fn entity(&mut self) -> EntityState {
        EntityState {
            id: EntityId(self.next()),
            kind: KindId(self.small()),
            stance: StanceId(self.small()),
            health: Health::new(u8::try_from(self.below(101)).unwrap_or(0)).unwrap_or_default(),
            position: Vec3::new(
                self.within(10_000.0),
                self.within(10_000.0),
                self.within(100.0),
            ),
            velocity: Vec3::new(
                self.within(MAX_SPEED),
                self.within(MAX_SPEED),
                self.within(MAX_SPEED),
            ),
            heading: self.within(10.0),
            lean: self.lean(),
            aboard: [None, Some(EntityId(self.next()))][self.below(2)],
        }
    }

    /// Half of them do not lean at all.
    fn lean(&mut self) -> Lean {
        let lean = Lean {
            pitch: self.within(FRAC_PI_2),
            roll: self.within(PI),
        };
        [Lean::default(), lean][self.below(2)]
    }

    fn motion(&mut self) -> Motion {
        let state = self.entity();
        Motion {
            placed: Tick(self.next() % (MAX_TICK.0 + 1)),
            position: state.position,
            velocity: state.velocity,
            heading: state.heading,
            lean: state.lean,
        }
    }
}

/// The largest entity that the codec writes.
#[expect(clippy::unwrap_used, reason = "0 is a health")]
fn largest() -> EntityState {
    let far = -MAX_COORDINATE;
    let fast = -MAX_SPEED;
    EntityState {
        id: EntityId(u64::MAX),
        kind: KindId(u16::MAX),
        stance: StanceId(u16::MAX),
        health: Health::new(0).unwrap(),
        position: Vec3::new(far, far, far),
        velocity: Vec3::new(fast, fast, fast),
        heading: -0.001,
        lean: Lean {
            pitch: -FRAC_PI_2,
            roll: -PI,
        },
        aboard: Some(EntityId(u64::MAX)),
    }
}

fn assert_close(sent: &EntityState, got: &EntityState) {
    let whole = |state: &EntityState| {
        let what = (state.id, state.kind, state.stance, state.health);
        (what, state.aboard)
    };
    assert_eq!(whole(sent), whole(got));
    for (sent, got) in [(sent.position, got.position), (sent.velocity, got.velocity)] {
        for (sent, got) in [(sent.x, got.x), (sent.y, got.y), (sent.z, got.z)] {
            // Half a centimeter, plus what an f32 loses at 10 km.
            assert!((sent - got).abs() <= 0.006, "{sent} came back as {got}");
        }
    }
    for (sent, got) in [
        (sent.heading, got.heading),
        (sent.lean.pitch, got.lean.pitch),
        (sent.lean.roll, got.lean.roll),
    ] {
        let turned = (sent - got).rem_euclid(TAU);
        assert!(
            turned.min(TAU - turned) <= TAU / 16384.0,
            "{sent:?} {got:?}"
        );
    }
    assert!((0.0..TAU).contains(&got.heading));
}

/// As many shots as fit, each as long as one can be.
#[expect(clippy::unwrap_used, reason = "few shots, in order")]
fn most_shots() -> Shots {
    let far = -MAX_COORDINATE;
    let most = u32::try_from(Shots::MOST).unwrap();
    Shots::new((0..most).map(|n| Shot {
        number: ShotNumber(u32::MAX - most + 1 + n),
        seen: MAX_TICK,
        at: Vec3::new(far, far, far),
    }))
    .unwrap()
}

#[test]
fn shots_out_of_order_or_too_many_are_refused() {
    let of = |numbers: &[u32]| {
        Shots::new(numbers.iter().map(|&number| Shot {
            number: ShotNumber(number),
            ..Shot::default()
        }))
    };
    assert!(of(&[1, 2, 7]).is_some());
    for wrong in [&[0][..], &[2, 2], &[2, 1], &[1, 2, 3, 4, 5, 6, 7, 8, 9]] {
        assert_eq!(of(wrong), None, "{wrong:?}");
    }

    // The same on the way in, where anything can come.
    let decode = |shots: &[(u32, i32)]| {
        let shots = shots
            .iter()
            .map(|&(number, x_cm)| RawShot { number, x_cm })
            .collect();
        let raw = RawFromClient {
            input: Some(RawInput {
                shots,
                ..RawInput::default()
            }),
        };
        FromClient::decode(&raw.encode_to_vec())
    };
    assert!(decode(&[(1, 5), (2, -5)]).is_ok());
    for wrong in [&[(0, 0)][..], &[(2, 0), (1, 0)], &[(1, i32::MAX)]] {
        assert_eq!(decode(wrong), Err(DecodeError::Invalid), "{wrong:?}");
    }
}

#[test]
fn what_a_player_says_comes_back() {
    let wish = Wish::new(0.6, -0.8)
        .unwrap()
        .with_stance(StanceId(u16::MAX));
    let messages = [
        FromClient::Hello {
            version: 1,
            nonce: u64::MAX,
            entity: EntityId(u64::MAX),
            cookie: Some(u64::MAX),
        },
        FromClient::Hello {
            version: 0,
            nonce: 0,
            entity: EntityId(0),
            cookie: None,
        },
        FromClient::Input {
            session: Session(7),
            sequence: Sequence(u32::MAX),
            seen: MAX_TICK,
            wish,
            shots: most_shots(),
            board: None,
            motion: None,
        },
        FromClient::Input {
            session: Session(7),
            sequence: Sequence(1),
            seen: Tick(0),
            wish: Wish::STAY,
            shots: Shots::NONE,
            board: None,
            motion: None,
        },
        FromClient::Bye {
            session: Session(u64::MAX),
        },
    ];
    for message in messages {
        assert_eq!(FromClient::decode(&message.encode()), Ok(message));
    }
}

#[test]
fn what_a_gateway_says_comes_back() {
    let messages = [
        ToClient::Challenge {
            nonce: 1,
            cookie: u64::MAX,
        },
        ToClient::Welcome {
            nonce: 2,
            session: Session(3),
        },
        ToClient::Refused {
            nonce: 4,
            reason: Refusal::Version,
        },
        ToClient::Refused {
            nonce: 4,
            reason: Refusal::Full,
        },
        ToClient::State {
            tick: Tick(9),
            applied: None,
            shot: ShotNumber(0),
            entities: Vec::new(),
            placed: None,
        },
        ToClient::State {
            tick: Tick(9),
            applied: Some(Sequence(0)),
            shot: ShotNumber(u32::MAX),
            entities: Vec::new(),
            placed: None,
        },
        ToClient::Alive,
        ToClient::Gone {
            session: Session(5),
        },
        ToClient::Replaced {
            session: Session(6),
        },
    ];
    for message in messages {
        let datagrams = message.encode();
        assert_eq!(datagrams.len(), 1);
        assert_eq!(ToClient::decode(&datagrams[0]), Ok(message));
    }
}

#[test]
fn what_a_gateway_and_a_zone_say_comes_back() {
    for message in [
        ToZone::Listen,
        ToZone::Inputs(vec![ZoneInput {
            entity: EntityId(1),
            connection: ConnectionId(u64::MAX),
            sequence: Sequence(2),
            seen: Tick(3),
            wish: Wish::new(1.0, 0.0).unwrap(),
            shots: most_shots(),
            board: None,
            motion: None,
        }]),
    ] {
        assert_eq!(ToZone::decode(&message.encode()[0]), Ok(message));
    }
    let still = EntityState {
        id: EntityId(4),
        kind: KindId::default(),
        stance: StanceId::default(),
        health: Health::FULL,
        position: Vec3::new(1.25, -3.5, 0.0),
        velocity: Vec3::default(),
        heading: 0.0,
        lean: Lean::default(),
        aboard: None,
    };
    let message = FromZone::States {
        tick: Tick(8),
        states: vec![
            ZoneEntity {
                state: still,
                controlled: None,
            },
            ZoneEntity {
                state: still,
                controlled: Some(Controlled {
                    connection: ConnectionId(0),
                    sequence: Sequence(0),
                    shot: ShotNumber(0),
                    placed: None,
                }),
            },
        ],
    };
    let datagrams = message.encode();
    assert_eq!(datagrams.len(), 1);
    assert_eq!(FromZone::decode(&datagrams[0]), Ok(message));
}

#[test]
fn states_of_any_number_of_entities_are_split_and_come_back_rounded() {
    let mut random = Random(1);
    for count in [0, 1, 27, 28, 29, 100, 1000, 5000] {
        for typical in [false, true] {
            let sent: Vec<EntityState> = (0..count)
                .map(|_| if typical { random.entity() } else { largest() })
                .collect();
            let tick = if typical { Tick(1) } else { MAX_TICK };
            let applied = Some(Sequence(u32::MAX));
            let shot = ShotNumber(u32::MAX);
            let placed = if typical { None } else { Some(MAX_TICK) };
            let to_client = ToClient::State {
                tick,
                applied,
                shot,
                entities: sent.clone(),
                placed,
            }
            .encode();
            let from_zone = FromZone::States {
                tick,
                states: sent
                    .iter()
                    .map(|&state| ZoneEntity {
                        state,
                        controlled: Some(Controlled {
                            connection: ConnectionId(u64::MAX),
                            sequence: Sequence(u32::MAX),
                            shot: ShotNumber(u32::MAX),
                            placed,
                        }),
                    })
                    .collect(),
            }
            .encode();
            let mut got = Vec::new();
            for datagram in &to_client {
                assert!(datagram.len() <= MAX_DATAGRAM, "{}", datagram.len());
                let Ok(ToClient::State {
                    tick: got_tick,
                    applied: got_applied,
                    shot: got_shot,
                    placed: got_placed,
                    entities,
                }) = ToClient::decode(datagram)
                else {
                    panic!("not a state");
                };
                assert_eq!((got_tick, got_applied, got_shot), (tick, applied, shot));
                assert_eq!(got_placed, placed);
                got.extend(entities);
            }
            let mut zone = Vec::new();
            for datagram in &from_zone {
                assert!(datagram.len() <= MAX_DATAGRAM, "{}", datagram.len());
                let Ok(FromZone::States { states, .. }) = FromZone::decode(datagram) else {
                    panic!("not states");
                };
                zone.extend(states.into_iter().map(|entity| entity.state));
            }
            assert_eq!(got.len(), sent.len());
            assert_eq!(zone, got);
            for (sent, got) in sent.iter().zip(&got) {
                assert_close(sent, got);
            }
        }
    }
}

/// The gateway encodes each entity once and copies its bytes. What a client gets must not show it.
#[test]
fn a_state_of_copied_entities_is_the_same_bytes_as_one_encoded_whole() {
    let mut random = Random(4);
    for round in 0..2000 {
        let entities: Vec<EntityState> = (0..random.below(130))
            .map(|_| match random.below(4) {
                0 => largest(),
                // Every field at 0 is left out.
                1 => EntityState {
                    id: EntityId(0),
                    kind: KindId::default(),
                    stance: StanceId::default(),
                    health: Health::FULL,
                    position: Vec3::default(),
                    velocity: Vec3::default(),
                    heading: 0.0,
                    lean: Lean::default(),
                    aboard: None,
                },
                _ => random.entity(),
            })
            .collect();
        let tick = [Tick(0), Tick(1), Tick(34_000_000_000), Tick(u64::MAX)][random.below(4)];
        let applied = [None, Some(Sequence(0)), Some(Sequence(u32::MAX))][random.below(3)];
        let shot = [ShotNumber(0), ShotNumber(1), ShotNumber(u32::MAX)][random.below(3)];

        let placed = [None, Some(Tick(1)), Some(MAX_TICK)][random.below(3)];
        let encoded: Vec<EncodedEntity> = entities.iter().map(EncodedEntity::new).collect();
        let mut copied = Vec::new();
        encode_state(tick, applied, shot, placed, &encoded, |datagram| {
            copied.push(datagram.to_vec());
        });
        let whole = ToClient::State {
            tick,
            applied,
            shot,
            entities,
            placed,
        }
        .encode();
        assert!(copied == whole, "round {round}, {} entities", encoded.len());
    }
}

#[test]
fn one_entity_adds_at_most_the_stated_bytes() {
    let length = |count: usize, entity: EntityState| {
        let state = ToClient::State {
            tick: Tick(1),
            applied: None,
            shot: ShotNumber(0),
            entities: vec![entity; count],
            placed: None,
        };
        state.encode()[0].len()
    };
    // Past the length of the outer message, which takes one more byte from 128 on.
    assert_eq!(
        length(11, largest()) - length(10, largest()),
        MAX_ENTITY_BYTES
    );
    let typical = EntityState {
        id: EntityId(100_000),
        kind: KindId::default(),
        stance: StanceId::default(),
        health: Health::FULL,
        position: Vec3::new(3_000.0, -2_000.0, 30.0),
        velocity: Vec3::new(1.0, -1.0, 0.0),
        heading: 2.0,
        lean: Lean::default(),
        aboard: None,
    };
    assert_eq!(length(11, typical) - length(10, typical), 26);
}

#[test]
fn values_that_are_not_finite_or_absurd_are_brought_within_the_limits() {
    let wild = EntityState {
        id: EntityId(1),
        kind: KindId::default(),
        stance: StanceId::default(),
        health: Health::FULL,
        position: Vec3::new(f32::NAN, f32::INFINITY, -1e30),
        velocity: Vec3::new(f32::NEG_INFINITY, f32::MAX, f32::NAN),
        heading: f32::NAN,
        lean: Lean {
            pitch: f32::NAN,
            roll: f32::INFINITY,
        },
        aboard: None,
    };
    let datagrams = ToClient::State {
        tick: Tick(u64::MAX),
        applied: None,
        shot: ShotNumber(0),
        entities: vec![wild],
        placed: None,
    }
    .encode();
    assert_eq!(
        ToClient::decode(&datagrams[0]),
        Ok(ToClient::State {
            tick: MAX_TICK,
            applied: None,
            shot: ShotNumber(0),
            entities: vec![EntityState {
                id: EntityId(1),
                kind: KindId::default(),
                stance: StanceId::default(),
                health: Health::FULL,
                position: Vec3::new(0.0, MAX_COORDINATE, -MAX_COORDINATE),
                velocity: Vec3::new(-MAX_SPEED, MAX_SPEED, 0.0),
                heading: 0.0,
                lean: Lean::default(),
                aboard: None,
            }],
            placed: None,
        })
    );
}

fn assert_close_motion(sent: &Motion, got: &Motion) {
    assert_eq!(sent.placed, got.placed);
    let state = |motion: &Motion| EntityState {
        position: motion.position,
        velocity: motion.velocity,
        heading: motion.heading,
        lean: motion.lean,
        ..largest()
    };
    assert_close(&state(sent), &state(got));
}

#[test]
fn what_a_driver_says_comes_back_on_both_hops() {
    let mut random = Random(5);
    for round in 0..2000 {
        let ride = EntityId(1 + random.next() % (u64::MAX - 1));
        let board = [None, Some(Board::OnFoot), Some(Board::In(ride))][random.below(3)];
        let motion = (random.below(4) > 0).then(|| random.motion());
        let message = FromClient::Input {
            session: Session(random.next()),
            sequence: Sequence(1),
            seen: MAX_TICK,
            wish: Wish::STAY,
            shots: most_shots(),
            board,
            motion,
        };
        let Ok(FromClient::Input {
            board: got_board,
            motion: got_motion,
            ..
        }) = FromClient::decode(&message.encode())
        else {
            panic!("round {round}: not an input");
        };
        let to_zone = ToZone::Inputs(vec![ZoneInput {
            entity: EntityId(u64::MAX),
            connection: ConnectionId(u64::MAX),
            sequence: Sequence(u32::MAX),
            seen: MAX_TICK,
            wish: Wish::STAY,
            shots: most_shots(),
            board: got_board,
            motion: got_motion,
        }]);
        let bytes = to_zone.encode().remove(0);
        assert!(bytes.len() <= MAX_DATAGRAM, "{}", bytes.len());
        // What has been rounded once stays as it is.
        assert_eq!(ToZone::decode(&bytes), Ok(to_zone), "round {round}");
        assert_eq!(got_board, board);
        assert_eq!(got_motion.is_some(), motion.is_some());
        if let (Some(sent), Some(got)) = (motion, got_motion) {
            assert_close_motion(&sent, &got);
        }
    }
}

#[derive(Clone, PartialEq, Message)]
struct RawMotion {
    #[prost(uint64, tag = "1")]
    placed: u64,
    #[prost(sint32, tag = "2")]
    x_cm: i32,
    #[prost(sint32, tag = "5")]
    east_cm_s: i32,
    #[prost(uint32, tag = "8")]
    heading: u32,
    #[prost(sint32, tag = "9")]
    pitch: i32,
    #[prost(sint32, tag = "10")]
    roll: i32,
}

#[derive(Clone, PartialEq, Message)]
struct RawDriving {
    #[prost(message, optional, tag = "9")]
    motion: Option<RawMotion>,
}

#[derive(Clone, PartialEq, Message)]
struct RawFromDriver {
    #[prost(message, optional, tag = "2")]
    input: Option<RawDriving>,
}

#[test]
fn a_motion_outside_the_limits_is_refused() {
    let decode = |motion: RawMotion| {
        let input = Some(RawDriving {
            motion: Some(motion),
        });
        FromClient::decode(&RawFromDriver { input }.encode_to_vec())
    };
    let fine = RawMotion::default();
    assert!(decode(fine.clone()).is_ok());
    for wrong in [
        RawMotion {
            placed: MAX_TICK.0 + 1,
            ..fine.clone()
        },
        RawMotion {
            x_cm: i32::MAX,
            ..fine.clone()
        },
        RawMotion {
            east_cm_s: 20_001,
            ..fine.clone()
        },
        RawMotion {
            heading: 16384,
            ..fine.clone()
        },
        RawMotion {
            pitch: 8192,
            ..fine.clone()
        },
        RawMotion {
            roll: -8193,
            ..fine
        },
    ] {
        assert_eq!(decode(wrong), Err(DecodeError::Invalid));
    }
}

/// The schema again, to write what our encoder never writes.
#[derive(Clone, PartialEq, Message)]
struct RawEntity {
    #[prost(sint32, tag = "2")]
    x_cm: i32,
    #[prost(sint32, tag = "5")]
    east_cm_s: i32,
    #[prost(uint32, tag = "8")]
    heading: u32,
    #[prost(uint32, tag = "9")]
    kind: u32,
    #[prost(uint32, tag = "10")]
    stance: u32,
    #[prost(uint32, tag = "11")]
    lost_health: u32,
}

#[derive(Clone, PartialEq, Message)]
struct RawState {
    #[prost(uint64, tag = "1")]
    tick: u64,
    #[prost(message, repeated, tag = "5")]
    entities: Vec<RawEntity>,
}

#[derive(Clone, PartialEq, Message)]
struct RawToClient {
    #[prost(message, optional, tag = "4")]
    state: Option<RawState>,
}

#[derive(Clone, PartialEq, Message)]
struct RawInput {
    #[prost(uint64, tag = "3")]
    seen: u64,
    #[prost(sint32, tag = "4")]
    east: i32,
    #[prost(uint32, tag = "6")]
    stance: u32,
    #[prost(message, repeated, tag = "7")]
    shots: Vec<RawShot>,
}

#[derive(Clone, PartialEq, Message)]
struct RawShot {
    #[prost(uint32, tag = "1")]
    number: u32,
    #[prost(sint32, tag = "3")]
    x_cm: i32,
}

#[derive(Clone, PartialEq, Message)]
struct RawFromClient {
    #[prost(message, optional, tag = "2")]
    input: Option<RawInput>,
}

#[test]
fn a_decoder_refuses_absurd_values() {
    let state = |tick, entity| {
        RawToClient {
            state: Some(RawState {
                tick,
                entities: vec![entity],
            }),
        }
        .encode_to_vec()
    };
    let fine = RawEntity::default();
    assert!(ToClient::decode(&state(MAX_TICK.0, fine.clone())).is_ok());
    for bytes in [
        state(MAX_TICK.0 + 1, fine.clone()),
        state(
            1,
            RawEntity {
                x_cm: i32::MAX,
                ..fine.clone()
            },
        ),
        state(
            1,
            RawEntity {
                x_cm: -10_000_001,
                ..fine.clone()
            },
        ),
        state(
            1,
            RawEntity {
                east_cm_s: 20_001,
                ..fine.clone()
            },
        ),
        state(
            1,
            RawEntity {
                heading: 16384,
                ..fine.clone()
            },
        ),
        state(
            1,
            RawEntity {
                kind: 65_536,
                ..fine.clone()
            },
        ),
        state(
            1,
            RawEntity {
                stance: 65_536,
                ..fine.clone()
            },
        ),
        state(
            1,
            RawEntity {
                lost_health: 101,
                ..fine.clone()
            },
        ),
        state(
            1,
            RawEntity {
                lost_health: 256,
                ..fine.clone()
            },
        ),
    ] {
        assert_eq!(ToClient::decode(&bytes), Err(DecodeError::Invalid));
    }
    for input in [
        RawInput {
            seen: 0,
            east: 1001,
            stance: 0,
            ..RawInput::default()
        },
        RawInput {
            seen: u64::MAX,
            east: 0,
            stance: 0,
            ..RawInput::default()
        },
        RawInput {
            seen: 0,
            east: 0,
            stance: 65_536,
            ..RawInput::default()
        },
    ] {
        let bytes = RawFromClient { input: Some(input) }.encode_to_vec();
        assert_eq!(FromClient::decode(&bytes), Err(DecodeError::Invalid));
    }
}

fn hello(cookie: Option<u64>) -> Vec<u8> {
    FromClient::Hello {
        version: u32::MAX,
        nonce: u64::MAX,
        entity: EntityId(u64::MAX),
        cookie,
    }
    .encode()
}

#[test]
fn no_answer_to_an_unproven_address_is_longer_than_the_question() {
    #[derive(Clone, PartialEq, Message)]
    struct Empty {}
    #[derive(Clone, PartialEq, Message)]
    struct Bare {
        #[prost(message, optional, tag = "1")]
        hello: Option<Empty>,
    }

    let short = Bare {
        hello: Some(Empty {}),
    }
    .encode_to_vec();
    assert_eq!(FromClient::decode(&short), Err(DecodeError::ShortHello));

    for cookie in [None, Some(0), Some(u64::MAX)] {
        assert_eq!(hello(cookie).len(), HELLO_SIZE);
    }
    for answer in [
        ToClient::Challenge {
            nonce: u64::MAX,
            cookie: u64::MAX,
        },
        ToClient::Welcome {
            nonce: u64::MAX,
            session: Session(u64::MAX),
        },
        ToClient::Refused {
            nonce: u64::MAX,
            reason: Refusal::Full,
        },
    ] {
        assert!(answer.encode()[0].len() <= HELLO_SIZE);
    }

    // An input with a session that nobody gave gets `Gone`, one with an earlier session `Replaced`.
    for session in [Session(0), Session(1), Session(u64::MAX)] {
        let input = FromClient::Input {
            session,
            sequence: Sequence(0),
            seen: Tick(0),
            wish: Wish::STAY,
            shots: Shots::NONE,
            board: None,
            motion: None,
        };
        for answer in [ToClient::Gone { session }, ToClient::Replaced { session }] {
            assert!(answer.encode()[0].len() <= input.encode().len());
        }
    }
}

#[test]
fn the_inputs_of_many_players_share_datagrams_and_keep_their_order() {
    let sent: Vec<ZoneInput> = (0..1000)
        .map(|n| ZoneInput {
            entity: EntityId(1000 + n),
            connection: ConnectionId(1_700_000_000_000 + n),
            sequence: Sequence(5000),
            seen: Tick(34_000_000_000),
            wish: Wish::new(0.6, -0.7).unwrap(),
            // Some are as long as they can be.
            shots: if n % 100 == 0 {
                most_shots()
            } else {
                Shots::NONE
            },
            board: None,
            motion: None,
        })
        .collect();
    let datagrams = ToZone::Inputs(sent.clone()).encode();
    assert!(datagrams.len() < 50, "{} datagrams", datagrams.len());
    let mut got = Vec::new();
    for datagram in &datagrams {
        assert!(datagram.len() <= MAX_DATAGRAM, "{}", datagram.len());
        match ToZone::decode(datagram) {
            Ok(ToZone::Inputs(inputs)) => got.extend(inputs),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(got, sent);
}

#[test]
fn any_bytes_give_a_value_or_an_error() {
    let too_long = vec![0; MAX_DATAGRAM + 1];
    assert_eq!(FromClient::decode(&too_long), Err(DecodeError::TooLong));
    assert_eq!(ToClient::decode(&too_long), Err(DecodeError::TooLong));
    assert_eq!(ToZone::decode(&too_long), Err(DecodeError::TooLong));
    assert_eq!(FromZone::decode(&too_long), Err(DecodeError::TooLong));

    let mut random = Random(2);
    let entities: Vec<EntityState> = (0..20).map(|_| random.entity()).collect();
    let mut valid = vec![hello(Some(1))];
    valid.extend(
        ToClient::State {
            tick: Tick(5),
            applied: Some(Sequence(1)),
            shot: ShotNumber(1),
            entities: entities.clone(),
            placed: None,
        }
        .encode(),
    );
    valid.extend(
        FromZone::States {
            tick: Tick(5),
            states: entities
                .iter()
                .map(|&state| ZoneEntity {
                    state,
                    controlled: Some(Controlled {
                        connection: ConnectionId(1),
                        sequence: Sequence(1),
                        shot: ShotNumber(0),
                        placed: None,
                    }),
                })
                .collect(),
        }
        .encode(),
    );
    valid.push(
        ToZone::Inputs(vec![ZoneInput {
            entity: EntityId(1),
            connection: ConnectionId(2),
            sequence: Sequence(3),
            seen: Tick(4),
            wish: Wish::STAY,
            shots: most_shots(),
            board: None,
            motion: None,
        }])
        .encode()
        .remove(0),
    );

    let decode_all = |bytes: &[u8]| {
        FromClient::decode(bytes).ok();
        ToClient::decode(bytes).ok();
        ToZone::decode(bytes).ok();
        FromZone::decode(bytes).ok();
    };
    for _ in 0..50_000 {
        // Noise.
        let length = random.below(MAX_DATAGRAM + 1);
        let noise: Vec<u8> = (0..length)
            .map(|_| random.next().to_le_bytes()[0])
            .collect();
        decode_all(&noise);
        // A real message, broken: some bytes changed, then cut anywhere.
        let mut broken = valid[random.below(valid.len())].clone();
        for _ in 0..=random.below(4) {
            let at = random.below(broken.len());
            broken[at] = random.next().to_le_bytes()[0];
        }
        broken.truncate(1 + random.below(broken.len()));
        decode_all(&broken);
    }
}
