//! Messages to bytes and back. This is the only place that reads bytes from the network.
//!
//! Decoding gives a value or an error, whatever the bytes. An input longer than [`MAX_DATAGRAM`] is refused before
//! anything is read, which bounds what decoding allocates.
//!
//! Positions and velocities are rounded to 1 cm and 1 cm/s, headings to 1/16384 of a turn, wishes to 1/1000,
//! points aimed at to 1 cm.
//! Encoding brings a value outside the limits back to the limit, and a value that is not a number to 0.

use std::{error::Error, f32::consts::TAU, fmt};

use prost::Message;
use worldsim_core::{
    Board, EntityId, EntityState, Health, KindId, Lean, Motion, Shot, ShotNumber, Shots, StanceId,
    Tick, Vec3, Wish,
};

use crate::{
    ConnectionId, Controlled, FromClient, FromZone, MAX_DATAGRAM, Refusal, Sequence, Session,
    ToClient, ToZone, ZoneEntity, ZoneInput, proto,
};

/// A coordinate is at most this far from the origin, in meters.
pub const MAX_COORDINATE: f32 = 100_000.0;
/// No part of a velocity is larger, in meters per second.
pub const MAX_SPEED: f32 = 200.0;
/// No tick is later. At 20 per second this is millions of years, and JavaScript holds it exactly.
pub const MAX_TICK: Tick = Tick(1 << 53);
/// The least length of a [`FromClient::Hello`] datagram. No answer to it is longer.
pub const HELLO_SIZE: usize = 64;
/// The most that one entity adds to a [`ToClient::State`] datagram. A typical one adds about 30.
pub const MAX_ENTITY_BYTES: usize = 70;

const HEADINGS: u32 = 1 << 14;
const HALF_TURN: i32 = 1 << 13;
const CENTIMETERS: f32 = 100.0;
const THOUSANDTHS: f32 = 1000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// Longer than [`MAX_DATAGRAM`].
    TooLong,
    /// A hello shorter than [`HELLO_SIZE`].
    ShortHello,
    /// Not the protobuf of this message.
    Malformed,
    /// A field is missing, or holds a value outside its limits.
    Invalid,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooLong => "datagram longer than the maximum",
            Self::ShortHello => "hello without its padding",
            Self::Malformed => "not a message",
            Self::Invalid => "a field is missing or out of range",
        })
    }
}

impl Error for DecodeError {}

impl FromClient {
    pub fn encode(&self) -> Vec<u8> {
        use proto::from_client::Message as M;
        let message = match *self {
            Self::Hello {
                version,
                nonce,
                entity,
                cookie,
            } => return encode_hello(version, nonce, entity, cookie),
            Self::Input {
                session,
                sequence,
                seen,
                wish,
                shots,
                board,
                motion,
            } => {
                let (east, north) = encode_wish(wish);
                M::Input(proto::Input {
                    session: session.0,
                    sequence: sequence.0,
                    seen: seen.0.min(MAX_TICK.0),
                    east,
                    north,
                    stance: wish.stance().0.into(),
                    shots: encode_shots(&shots),
                    board: board.map(encode_board),
                    motion: motion.map(encode_motion),
                })
            }
            Self::Bye { session } => M::Bye(proto::Bye { session: session.0 }),
        };
        proto::FromClient {
            message: Some(message),
        }
        .encode_to_vec()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        use proto::from_client::Message as M;
        let message = read::<proto::FromClient>(bytes)?
            .message
            .ok_or(DecodeError::Invalid)?;
        Ok(match message {
            M::Hello(hello) => {
                if bytes.len() < HELLO_SIZE {
                    return Err(DecodeError::ShortHello);
                }
                Self::Hello {
                    version: hello.version,
                    nonce: hello.nonce,
                    entity: EntityId(hello.entity),
                    cookie: hello.cookie,
                }
            }
            M::Input(input) => Self::Input {
                session: Session(input.session),
                sequence: Sequence(input.sequence),
                seen: decode_tick(input.seen)?,
                wish: decode_wish(input.east, input.north, input.stance)?,
                shots: decode_shots(&input.shots)?,
                board: input.board.map(decode_board),
                motion: input.motion.as_ref().map(decode_motion).transpose()?,
            },
            M::Bye(bye) => Self::Bye {
                session: Session(bye.session),
            },
        })
    }
}

fn encode_hello(version: u32, nonce: u64, entity: EntityId, cookie: Option<u64>) -> Vec<u8> {
    let mut hello = proto::Hello {
        version,
        nonce,
        entity: entity.0,
        cookie,
        padding: Vec::new(),
    };
    let wrap = |hello: proto::Hello| proto::FromClient {
        message: Some(proto::from_client::Message::Hello(hello)),
    };
    // The padding costs its tag, its length and its bytes.
    let padding = HELLO_SIZE.saturating_sub(wrap(hello.clone()).encoded_len() + 2);
    hello.padding = vec![0; padding];
    wrap(hello).encode_to_vec()
}

impl ToClient {
    /// One datagram, or several for a state with many entities. Never none.
    pub fn encode(&self) -> Vec<Vec<u8>> {
        use proto::to_client::Message as M;
        let wrap = |message| {
            proto::ToClient {
                message: Some(message),
            }
            .encode_to_vec()
        };
        let message = match self {
            Self::State {
                tick,
                applied,
                shot,
                placed,
                entities,
            } => {
                let empty = proto::State {
                    tick: tick.0.min(MAX_TICK.0),
                    applied: applied.map(|sequence| sequence.0),
                    entities: Vec::new(),
                    shot: shot.0,
                    placed: encode_placed(*placed),
                };
                return split(empty.encoded_len(), entities.iter().map(encode_entity))
                    .into_iter()
                    .map(|entities| {
                        wrap(M::State(proto::State {
                            entities,
                            ..empty.clone()
                        }))
                    })
                    .collect();
            }
            &Self::Challenge { nonce, cookie } => M::Challenge(proto::Challenge { nonce, cookie }),
            &Self::Welcome { nonce, session } => M::Welcome(proto::Welcome {
                nonce,
                session: session.0,
            }),
            &Self::Refused { nonce, reason } => M::Refused(proto::Refused {
                nonce,
                reason: match reason {
                    Refusal::Version => proto::Refusal::Version,
                    Refusal::Full => proto::Refusal::Full,
                }
                .into(),
            }),
            Self::Alive => M::Alive(proto::Alive {}),
            &Self::Gone { session } => M::Gone(proto::Gone { session: session.0 }),
            &Self::Replaced { session } => M::Replaced(proto::Replaced { session: session.0 }),
        };
        vec![wrap(message)]
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        use proto::to_client::Message as M;
        let message = read::<proto::ToClient>(bytes)?
            .message
            .ok_or(DecodeError::Invalid)?;
        Ok(match message {
            M::Challenge(challenge) => Self::Challenge {
                nonce: challenge.nonce,
                cookie: challenge.cookie,
            },
            M::Welcome(welcome) => Self::Welcome {
                nonce: welcome.nonce,
                session: Session(welcome.session),
            },
            M::Refused(refused) => Self::Refused {
                nonce: refused.nonce,
                reason: match proto::Refusal::try_from(refused.reason) {
                    Ok(proto::Refusal::Version) => Refusal::Version,
                    Ok(proto::Refusal::Full) => Refusal::Full,
                    Ok(proto::Refusal::Unspecified) | Err(_) => return Err(DecodeError::Invalid),
                },
            },
            M::State(state) => Self::State {
                tick: decode_tick(state.tick)?,
                applied: state.applied.map(Sequence),
                shot: ShotNumber(state.shot),
                placed: decode_placed(state.placed)?,
                entities: state
                    .entities
                    .iter()
                    .map(decode_entity)
                    .collect::<Result<_, _>>()?,
            },
            M::Alive(proto::Alive {}) => Self::Alive,
            M::Gone(gone) => Self::Gone {
                session: Session(gone.session),
            },
            M::Replaced(replaced) => Self::Replaced {
                session: Session(replaced.session),
            },
        })
    }
}

/// An entity as the bytes that it adds to a [`ToClient::State`] datagram. Made once, and copied for each player who
/// sees it.
#[derive(Clone, Copy, Debug)]
pub struct EncodedEntity {
    /// Always copied whole: a copy of a fixed length is much faster. What comes after `length` is overwritten.
    bytes: [u8; MAX_ENTITY_BYTES],
    length: usize,
}

impl EncodedEntity {
    pub fn new(state: &EntityState) -> Self {
        // A state with nothing but this entity is the tag, the length and the bytes of the entity.
        let alone = proto::State {
            entities: vec![encode_entity(state)],
            ..proto::State::default()
        }
        .encode_to_vec();
        let mut bytes = [0; MAX_ENTITY_BYTES];
        bytes[..alone.len()].copy_from_slice(&alone);
        Self {
            bytes,
            length: alone.len(),
        }
    }

    /// Bytes that it adds to a datagram.
    pub fn size(&self) -> usize {
        self.length
    }
}

/// The datagrams that [`ToClient::encode`] gives for a [`ToClient::State`], byte for byte, handed to `send` one after
/// the other.
pub fn encode_state<'a>(
    tick: Tick,
    applied: Option<Sequence>,
    shot: ShotNumber,
    placed: Option<Tick>,
    entities: impl IntoIterator<Item = &'a EncodedEntity>,
    mut send: impl FnMut(&[u8]),
) {
    let empty = proto::ToClient {
        message: Some(proto::to_client::Message::State(proto::State {
            tick: tick.0.min(MAX_TICK.0),
            applied: applied.map(|sequence| sequence.0),
            entities: Vec::new(),
            shot: shot.0,
            placed: encode_placed(placed),
        })),
    }
    .encode_to_vec();
    // Its length takes one byte as long as it is empty, and two with a few entities.
    let (tag, fields) = (empty[0], &empty[2..]);
    let start = AROUND_STATE + fields.len();
    let mut buffer = [0; MAX_DATAGRAM + MAX_ENTITY_BYTES];
    buffer[AROUND_STATE..start].copy_from_slice(fields);

    let mut finish = |buffer: &mut [u8], end: usize| {
        let length = end - AROUND_STATE;
        #[expect(clippy::cast_possible_truncation, reason = "seven bits each")]
        let (low, high) = ((length & 0x7f) as u8, (length >> 7) as u8);
        if high == 0 {
            buffer[1..AROUND_STATE].copy_from_slice(&[tag, low]);
            send(&buffer[1..end]);
        } else {
            buffer[..AROUND_STATE].copy_from_slice(&[tag, low | 0x80, high]);
            send(&buffer[..end]);
        }
    };
    let mut end = start;
    for entity in entities {
        if end + entity.length > MAX_DATAGRAM {
            finish(&mut buffer, end);
            end = start;
        }
        buffer[end..end + MAX_ENTITY_BYTES].copy_from_slice(&entity.bytes);
        end += entity.length;
    }
    finish(&mut buffer, end);
}

impl ToZone {
    /// One datagram, or several for many inputs. Never none.
    pub fn encode(&self) -> Vec<Vec<u8>> {
        use proto::to_zone::Message as M;
        let wrap = |message| {
            proto::ToZone {
                message: Some(message),
            }
            .encode_to_vec()
        };
        match self {
            Self::Listen => vec![wrap(M::Listen(proto::Listen {}))],
            Self::Inputs(inputs) => split(0, inputs.iter().map(encode_zone_input))
                .into_iter()
                .map(|inputs| wrap(M::Inputs(proto::Inputs { inputs })))
                .collect(),
        }
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        use proto::to_zone::Message as M;
        let message = read::<proto::ToZone>(bytes)?
            .message
            .ok_or(DecodeError::Invalid)?;
        Ok(match message {
            M::Listen(proto::Listen {}) => Self::Listen,
            M::Inputs(proto::Inputs { inputs }) => Self::Inputs(
                inputs
                    .iter()
                    .map(decode_zone_input)
                    .collect::<Result<_, _>>()?,
            ),
        })
    }
}

fn encode_zone_input(input: &ZoneInput) -> proto::ZoneInput {
    let (east, north) = encode_wish(input.wish);
    proto::ZoneInput {
        entity: input.entity.0,
        connection: input.connection.0,
        sequence: input.sequence.0,
        seen: input.seen.0.min(MAX_TICK.0),
        east,
        north,
        stance: input.wish.stance().0.into(),
        shots: encode_shots(&input.shots),
        board: input.board.map(encode_board),
        motion: input.motion.map(encode_motion),
    }
}

fn decode_zone_input(input: &proto::ZoneInput) -> Result<ZoneInput, DecodeError> {
    Ok(ZoneInput {
        entity: EntityId(input.entity),
        connection: ConnectionId(input.connection),
        sequence: Sequence(input.sequence),
        seen: decode_tick(input.seen)?,
        wish: decode_wish(input.east, input.north, input.stance)?,
        shots: decode_shots(&input.shots)?,
        board: input.board.map(decode_board),
        motion: input.motion.as_ref().map(decode_motion).transpose()?,
    })
}

impl FromZone {
    /// One datagram, or several for many entities. Never none.
    pub fn encode(&self) -> Vec<Vec<u8>> {
        let Self::States { tick, states } = self;
        let empty = proto::States {
            tick: tick.0.min(MAX_TICK.0),
            entities: Vec::new(),
        };
        let entities = states.iter().map(|entity| proto::ZoneEntity {
            state: Some(encode_entity(&entity.state)),
            controlled: entity.controlled.map(|controlled| proto::Controlled {
                connection: controlled.connection.0,
                sequence: controlled.sequence.0,
                shot: controlled.shot.0,
                placed: encode_placed(controlled.placed),
            }),
        });
        split(empty.encoded_len(), entities)
            .into_iter()
            .map(|entities| {
                proto::FromZone {
                    message: Some(proto::from_zone::Message::States(proto::States {
                        entities,
                        ..empty.clone()
                    })),
                }
                .encode_to_vec()
            })
            .collect()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        let proto::from_zone::Message::States(states) = read::<proto::FromZone>(bytes)?
            .message
            .ok_or(DecodeError::Invalid)?;
        Ok(Self::States {
            tick: decode_tick(states.tick)?,
            states: states
                .entities
                .iter()
                .map(|entity| {
                    Ok(ZoneEntity {
                        state: decode_entity(entity.state.as_ref().ok_or(DecodeError::Invalid)?)?,
                        controlled: entity
                            .controlled
                            .map(|controlled| {
                                Ok(Controlled {
                                    connection: ConnectionId(controlled.connection),
                                    sequence: Sequence(controlled.sequence),
                                    shot: ShotNumber(controlled.shot),
                                    placed: decode_placed(controlled.placed)?,
                                })
                            })
                            .transpose()?,
                    })
                })
                .collect::<Result<_, _>>()?,
        })
    }
}

fn read<M: Message + Default>(bytes: &[u8]) -> Result<M, DecodeError> {
    if bytes.len() > MAX_DATAGRAM {
        return Err(DecodeError::TooLong);
    }
    M::decode(bytes).map_err(|_| DecodeError::Malformed)
}

/// The most that the tag and the length of the message around the states or the inputs take.
const AROUND_STATE: usize = 3;

/// Shares `items` out so that each datagram fits. `empty` is the length of the message without them.
fn split<E: Message>(empty: usize, items: impl Iterator<Item = E>) -> Vec<Vec<E>> {
    let mut parts = vec![Vec::new()];
    let mut length = empty + AROUND_STATE;
    for item in items {
        let own = item.encoded_len();
        let cost = 1 + prost::length_delimiter_len(own) + own;
        if length + cost > MAX_DATAGRAM {
            parts.push(Vec::new());
            length = empty + AROUND_STATE;
        }
        length += cost;
        if let Some(part) = parts.last_mut() {
            part.push(item);
        }
    }
    parts
}

/// `value` times `scale`, within `limit` times `scale`. The cast turns a value that is not a number into 0.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the limits are far inside an i32"
)]
fn whole(value: f32, scale: f32, limit: f32) -> i32 {
    (value.clamp(-limit, limit) * scale).round() as i32
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a value within its limit is exact in an f32"
)]
fn real(value: i32, scale: f32, limit: f32) -> Result<f32, DecodeError> {
    let most = whole(limit, scale, limit);
    if value < -most || value > most {
        return Err(DecodeError::Invalid);
    }
    Ok(value as f32 / scale)
}

fn decode_tick(tick: u64) -> Result<Tick, DecodeError> {
    if tick > MAX_TICK.0 {
        return Err(DecodeError::Invalid);
    }
    Ok(Tick(tick))
}

/// 0 stands for none: no ride is placed at the first tick.
fn encode_placed(placed: Option<Tick>) -> u64 {
    placed.map_or(0, |tick| tick.0.min(MAX_TICK.0))
}

fn decode_placed(placed: u64) -> Result<Option<Tick>, DecodeError> {
    Ok(Some(decode_tick(placed)?).filter(|&tick| tick > Tick(0)))
}

/// 0 stands for none: no ride has this ID.
fn encode_board(board: Board) -> u64 {
    match board {
        Board::OnFoot => 0,
        Board::In(ride) => ride.0,
    }
}

fn decode_board(board: u64) -> Board {
    decode_ride(board).map_or(Board::OnFoot, Board::In)
}

fn encode_ride(ride: Option<EntityId>) -> u64 {
    ride.map_or(0, |id| id.0)
}

fn decode_ride(ride: u64) -> Option<EntityId> {
    (ride != 0).then_some(EntityId(ride))
}

fn encode_motion(motion: Motion) -> proto::Motion {
    let position = |value| whole(value, CENTIMETERS, MAX_COORDINATE);
    let velocity = |value| whole(value, CENTIMETERS, MAX_SPEED);
    proto::Motion {
        placed: motion.placed.0.min(MAX_TICK.0),
        x_cm: position(motion.position.x),
        y_cm: position(motion.position.y),
        z_cm: position(motion.position.z),
        east_cm_s: velocity(motion.velocity.x),
        north_cm_s: velocity(motion.velocity.y),
        up_cm_s: velocity(motion.velocity.z),
        heading: encode_heading(motion.heading),
        pitch: encode_angle(motion.lean.pitch),
        roll: encode_angle(motion.lean.roll),
    }
}

fn decode_motion(motion: &proto::Motion) -> Result<Motion, DecodeError> {
    let position = |value| real(value, CENTIMETERS, MAX_COORDINATE);
    let velocity = |value| real(value, CENTIMETERS, MAX_SPEED);
    Motion::new(
        decode_tick(motion.placed)?,
        Vec3::new(
            position(motion.x_cm)?,
            position(motion.y_cm)?,
            position(motion.z_cm)?,
        ),
        Vec3::new(
            velocity(motion.east_cm_s)?,
            velocity(motion.north_cm_s)?,
            velocity(motion.up_cm_s)?,
        ),
        decode_heading(motion.heading)?,
        decode_lean(motion.pitch, motion.roll)?,
    )
    .ok_or(DecodeError::Invalid)
}

fn encode_wish(wish: Wish) -> (i32, i32) {
    (
        whole(wish.east(), THOUSANDTHS, 1.0),
        whole(wish.north(), THOUSANDTHS, 1.0),
    )
}

fn decode_wish(east: i32, north: i32, stance: u32) -> Result<Wish, DecodeError> {
    let wish = Wish::new(
        real(east, THOUSANDTHS, 1.0)?,
        real(north, THOUSANDTHS, 1.0)?,
    )
    .ok_or(DecodeError::Invalid)?;
    Ok(wish.with_stance(StanceId(small(stance)?)))
}

fn encode_shots(shots: &Shots) -> Vec<proto::Shot> {
    let position = |value| whole(value, CENTIMETERS, MAX_COORDINATE);
    shots
        .as_slice()
        .iter()
        .map(|shot| proto::Shot {
            number: shot.number.0,
            seen: shot.seen.0.min(MAX_TICK.0),
            x_cm: position(shot.at.x),
            y_cm: position(shot.at.y),
            z_cm: position(shot.at.z),
        })
        .collect()
}

fn decode_shots(shots: &[proto::Shot]) -> Result<Shots, DecodeError> {
    let position = |value| real(value, CENTIMETERS, MAX_COORDINATE);
    let shots = shots
        .iter()
        .map(|shot| {
            Ok(Shot {
                number: ShotNumber(shot.number),
                seen: decode_tick(shot.seen)?,
                at: Vec3::new(
                    position(shot.x_cm)?,
                    position(shot.y_cm)?,
                    position(shot.z_cm)?,
                ),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Shots::new(shots).ok_or(DecodeError::Invalid)
}

fn small<T: TryFrom<u32>>(value: u32) -> Result<T, DecodeError> {
    T::try_from(value).map_err(|_| DecodeError::Invalid)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "a part of a turn times 16384 is between 0 and 16384"
)]
fn encode_heading(radians: f32) -> u32 {
    // Not a number stays so through both operations, and the cast makes it 0.
    (radians.rem_euclid(TAU) / TAU * HEADINGS as f32).round() as u32 % HEADINGS
}

#[expect(clippy::cast_precision_loss, reason = "below 16384, exact in an f32")]
fn decode_heading(heading: u32) -> Result<f32, DecodeError> {
    if heading >= HEADINGS {
        return Err(DecodeError::Invalid);
    }
    Ok(heading as f32 / HEADINGS as f32 * TAU)
}

/// From minus half a turn to half a turn, so that a small lean takes few bytes.
#[expect(clippy::cast_possible_wrap, reason = "below 16384")]
fn encode_angle(radians: f32) -> i32 {
    let angle = encode_heading(radians) as i32;
    if angle >= HALF_TURN {
        angle - 2 * HALF_TURN
    } else {
        angle
    }
}

#[expect(clippy::cast_precision_loss, reason = "below 16384, exact in an f32")]
fn decode_lean(pitch: i32, roll: i32) -> Result<Lean, DecodeError> {
    let angle = |angle: i32| {
        (-HALF_TURN..HALF_TURN)
            .contains(&angle)
            .then_some(angle as f32 / HEADINGS as f32 * TAU)
            .ok_or(DecodeError::Invalid)
    };
    Ok(Lean {
        pitch: angle(pitch)?,
        roll: angle(roll)?,
    })
}

fn encode_entity(state: &EntityState) -> proto::Entity {
    let position = |value| whole(value, CENTIMETERS, MAX_COORDINATE);
    let velocity = |value| whole(value, CENTIMETERS, MAX_SPEED);
    proto::Entity {
        id: state.id.0,
        x_cm: position(state.position.x),
        y_cm: position(state.position.y),
        z_cm: position(state.position.z),
        east_cm_s: velocity(state.velocity.x),
        north_cm_s: velocity(state.velocity.y),
        up_cm_s: velocity(state.velocity.z),
        heading: encode_heading(state.heading),
        kind: state.kind.0.into(),
        stance: state.stance.0.into(),
        lost_health: (Health::FULL.percent() - state.health.percent()).into(),
        aboard: encode_ride(state.aboard),
        pitch: encode_angle(state.lean.pitch),
        roll: encode_angle(state.lean.roll),
    }
}

fn decode_entity(entity: &proto::Entity) -> Result<EntityState, DecodeError> {
    let position = |value| real(value, CENTIMETERS, MAX_COORDINATE);
    let velocity = |value| real(value, CENTIMETERS, MAX_SPEED);
    let health = Health::FULL
        .percent()
        .checked_sub(small(entity.lost_health)?)
        .and_then(Health::new)
        .ok_or(DecodeError::Invalid)?;
    Ok(EntityState {
        id: EntityId(entity.id),
        kind: KindId(small(entity.kind)?),
        stance: StanceId(small(entity.stance)?),
        health,
        position: Vec3::new(
            position(entity.x_cm)?,
            position(entity.y_cm)?,
            position(entity.z_cm)?,
        ),
        velocity: Vec3::new(
            velocity(entity.east_cm_s)?,
            velocity(entity.north_cm_s)?,
            velocity(entity.up_cm_s)?,
        ),
        heading: decode_heading(entity.heading)?,
        lean: decode_lean(entity.pitch, entity.roll)?,
        aboard: decode_ride(entity.aboard),
    })
}
