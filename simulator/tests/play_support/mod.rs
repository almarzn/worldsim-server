//! A stand-in for the gateway and the zone server: it moves players on open ground, with nothing in the way.

#![allow(
    dead_code,
    reason = "each test binary uses its own part of this module"
)]

use std::{collections::BTreeMap, net::SocketAddr, time::Duration};

use worldsim_core::{
    Board, EntityId, EntityState, Health, KindId, Lean, Motion, Shot, ShotNumber, Tick, Vec3, Wish,
};
use worldsim_network::{Datagrams, FromClient, Sequence, Session, ToClient};

pub const TOP_SPEED: f32 = 5.0;
const TICK: Duration = Duration::from_millis(50);

struct Player {
    address: SocketAddr,
    entity: EntityId,
    position: Vec3,
    wish: Wish,
    applied: Option<Sequence>,
    replaced: bool,
    /// The last shot answered, and all of them.
    shot: ShotNumber,
    fired: Vec<Shot>,
    board: Option<Board>,
    motion: Option<Motion>,
}

pub struct Server<D> {
    net: D,
    players: BTreeMap<u64, Player>,
    /// Entities with no player, told to everyone as they are.
    pub passers: Vec<EntityState>,
    /// A ride, and the `placed` of those who are at its wheel. It is told as one of the passers-by.
    pub wheel: Option<(EntityId, Tick)>,
    /// The height of the ground where a new player appears.
    pub ground: f32,
    tick: Tick,
    next_tick: Duration,
}

impl<D: Datagrams> Server<D> {
    pub fn new(net: D) -> Self {
        Self {
            net,
            players: BTreeMap::new(),
            passers: Vec::new(),
            wheel: None,
            ground: 0.0,
            tick: Tick(1),
            next_tick: Duration::ZERO,
        }
    }

    pub fn position(&self, entity: EntityId) -> Option<Vec3> {
        self.players
            .values()
            .find(|player| player.entity == entity && !player.replaced)
            .map(|player| player.position)
    }

    pub fn wish_of(&self, entity: EntityId) -> Option<Wish> {
        self.players
            .values()
            .find(|player| player.entity == entity && !player.replaced)
            .map(|player| player.wish)
    }

    /// The ride that the player of `entity` wishes to be in, and its last motion.
    pub fn rides_of(&self, entity: EntityId) -> Option<(Option<Board>, Option<Motion>)> {
        self.players
            .values()
            .find(|player| player.entity == entity && !player.replaced)
            .map(|player| (player.board, player.motion))
    }

    pub fn fired_by(&self, entity: EntityId) -> &[Shot] {
        self.players
            .values()
            .find(|player| player.entity == entity && !player.replaced)
            .map_or(&[], |player| &player.fired)
    }

    pub fn update(&mut self, now: Duration) {
        while let Some((from, bytes)) = self.net.receive() {
            let Ok(message) = FromClient::decode(&bytes) else {
                continue;
            };
            self.hear(from, &message);
        }
        if now >= self.next_tick {
            self.next_tick = now + TICK;
            self.step();
        }
    }

    fn send(&mut self, to: SocketAddr, message: &ToClient) {
        for datagram in message.encode() {
            self.net.send(to, &datagram);
        }
    }

    fn hear(&mut self, from: SocketAddr, message: &FromClient) {
        match *message {
            FromClient::Hello {
                nonce,
                entity,
                cookie,
                ..
            } => {
                if cookie != Some(nonce) {
                    self.send(
                        from,
                        &ToClient::Challenge {
                            nonce,
                            cookie: nonce,
                        },
                    );
                    return;
                }
                if !self.players.contains_key(&nonce) {
                    let ground = Vec3::new(0.0, 0.0, self.ground);
                    let position = self.position(entity).unwrap_or(ground);
                    for player in self.players.values_mut() {
                        player.replaced |= player.entity == entity;
                    }
                    let player = Player {
                        address: from,
                        entity,
                        position,
                        wish: Wish::STAY,
                        shot: ShotNumber(0),
                        fired: Vec::new(),
                        board: None,
                        motion: None,
                        applied: None,
                        replaced: false,
                    };
                    self.players.insert(nonce, player);
                }
                let session = Session(nonce);
                self.send(from, &ToClient::Welcome { nonce, session });
            }
            FromClient::Input {
                session,
                sequence,
                wish,
                shots,
                board,
                motion,
                ..
            } => match self.players.get_mut(&session.0) {
                Some(player) if player.replaced => {
                    self.send(from, &ToClient::Replaced { session });
                }
                Some(player) => {
                    if Some(sequence) > player.applied {
                        player.wish = wish;
                        (player.board, player.motion) = (board, motion);
                        player.applied = Some(sequence);
                        for &shot in shots.as_slice() {
                            if shot.number > player.shot {
                                player.shot = shot.number;
                                player.fired.push(shot);
                            }
                        }
                    }
                }
                None => self.send(from, &ToClient::Gone { session }),
            },
            FromClient::Bye { session } => {
                self.players.remove(&session.0);
            }
        }
    }

    fn step(&mut self) {
        self.tick.0 += 1;
        let seconds = TICK.as_secs_f32();
        for player in self.players.values_mut().filter(|player| !player.replaced) {
            player.position.x += player.wish.east() * TOP_SPEED * seconds;
            player.position.y += player.wish.north() * TOP_SPEED * seconds;
        }
        let states: Vec<EntityState> = self
            .players
            .values()
            .filter(|player| !player.replaced)
            .map(|player| EntityState {
                id: player.entity,
                kind: KindId(1),
                stance: player.wish.stance(),
                health: Health::FULL,
                position: player.position,
                velocity: Vec3::new(
                    player.wish.east() * TOP_SPEED,
                    player.wish.north() * TOP_SPEED,
                    0.0,
                ),
                heading: player.wish.north().atan2(player.wish.east()),
                lean: Lean::default(),
                aboard: self.wheel.map(|(ride, _)| ride),
            })
            .chain(self.passers.iter().copied())
            .collect();
        let messages: Vec<(SocketAddr, ToClient)> = self
            .players
            .values()
            .filter(|player| !player.replaced)
            .map(|player| {
                let state = ToClient::State {
                    tick: self.tick,
                    applied: player.applied,
                    shot: player.shot,
                    entities: states.clone(),
                    placed: self.wheel.map(|(_, placed)| placed),
                };
                (player.address, state)
            })
            .collect();
        for (to, message) in messages {
            self.send(to, &message);
        }
    }
}
