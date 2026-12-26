//! What the zone keeps of one player.

use std::collections::VecDeque;

use worldsim_core::{
    Ability, Board, EntityId, EntityState, KindId, Lean, Motion, Shot, ShotNumber, Shots, StanceId,
    TICKS_PER_SECOND, Tick, Universe, Vec3, Wish,
};

use crate::{
    Input, Taken, Traveller,
    harm::Life,
    simulation::{Controlled, Pose},
};

/// The most shots that wait to be fired.
const MOST_WAITING: usize = 4;
/// A shot that was aimed longer ago than this is not fired: 1 s.
const TOO_LATE: u64 = TICKS_PER_SECOND;

/// The last shot fired, until another one can be.
#[derive(Clone, Copy)]
struct Fired {
    /// The first tick at which it can fire again.
    until: Tick,
    /// How it holds itself until then.
    stance: StanceId,
}

pub(crate) struct Player {
    pub(crate) pose: Pose,
    pub(crate) wish: Wish,
    /// Where it wants to be. `None` if no device ever said.
    pub(crate) board: Option<Board>,
    /// From the newest packet, until the next tick takes it.
    pub(crate) motion: Option<Motion>,
    /// Of the last packet taken: connection, then sequence.
    pub(crate) number: (u64, u32),
    pub(crate) heard: Tick,
    /// The tick of the last load. What was sent before was meant for another world, whatever zone it was loaded in.
    pub(crate) loaded: Tick,
    pub(crate) life: Life,
    /// The tick at which it appeared, last got up, or got into or out of a ride. What it aimed at before, it aimed at from
    /// somewhere else.
    pub(crate) up_since: Tick,
    /// The last shot answered.
    answered: ShotNumber,
    /// Accepted, and still to fire.
    waiting: VecDeque<Shot>,
    fired: Option<Fired>,
}

impl Player {
    /// The shots of the packet that makes it appear are answered, and never fired.
    pub(crate) fn new(input: &Input, pose: Pose, now: Tick, loaded: Tick) -> Self {
        let last = input.shots.as_slice().last();
        Self {
            pose,
            wish: input.wish,
            board: input.board,
            motion: None,
            number: input.number(),
            heard: now,
            loaded,
            life: Life::FULL,
            up_since: now,
            answered: last.map_or_else(ShotNumber::default, |shot| shot.number),
            waiting: VecDeque::new(),
            fired: None,
        }
    }

    /// On foot: which ride it wants to be in means nothing elsewhere, and its client says it again.
    pub(crate) fn from_traveller(traveller: Traveller) -> Self {
        Self {
            pose: Pose {
                position: traveller.position,
                velocity: traveller.velocity,
                heading: traveller.heading,
            },
            wish: traveller.wish,
            board: None,
            motion: None,
            number: (traveller.connection, traveller.sequence),
            heard: traveller.heard,
            loaded: traveller.loaded,
            life: match traveller.out_since {
                Some(since) => Life::Out { since },
                None => Life::Up(traveller.health),
            },
            up_since: traveller.up_since,
            answered: traveller.answered,
            waiting: traveller.waiting.into(),
            fired: traveller
                .fired
                .map(|(until, stance)| Fired { until, stance }),
        }
    }

    pub(crate) fn traveller(&self) -> Traveller {
        Traveller {
            position: self.pose.position,
            velocity: self.pose.velocity,
            heading: self.pose.heading,
            wish: self.wish,
            connection: self.number.0,
            sequence: self.number.1,
            loaded: self.loaded,
            heard: self.heard,
            health: self.life.health(),
            out_since: match self.life {
                Life::Up(_) => None,
                Life::Out { since } => Some(since),
            },
            up_since: self.up_since,
            answered: self.answered,
            waiting: self.waiting.iter().copied().collect(),
            fired: self.fired.map(|fired| (fired.until, fired.stance)),
            asleep_since: None,
            taken: Taken::default(),
        }
    }

    /// Answers the shots of one new packet, and keeps those that it will fire. A shot is answered once, whether or not
    /// it is ever fired (`CheckShot` and `CheckShotSeen` of `proofs/gateway`).
    pub(crate) fn take_shots(&mut self, shots: &Shots) {
        for &shot in shots.as_slice() {
            if shot.number <= self.answered {
                continue;
            }
            self.answered = shot.number;
            if shot.seen >= self.up_since && self.life.is_up() && self.waiting.len() < MOST_WAITING
            {
                self.waiting.push_back(shot);
            }
        }
    }

    /// The shot to fire in this tick, if it can fire and has one that is not too old.
    pub(crate) fn next_shot(&mut self, now: Tick) -> Option<Shot> {
        if self.firing(now).is_some() {
            return None;
        }
        std::iter::from_fn(|| self.waiting.pop_front())
            .find(|shot| now.0.saturating_sub(shot.seen.0) <= TOO_LATE)
    }

    pub(crate) fn drop_shots(&mut self) {
        self.waiting.clear();
    }

    /// Nothing that it aimed before now is fired.
    pub(crate) fn aims_anew(&mut self, now: Tick) {
        self.up_since = now;
        self.waiting.clear();
    }

    pub(crate) fn fire(&mut self, ability: &Ability, now: Tick) {
        self.fired = Some(Fired {
            until: Tick(now.0.saturating_add(ability.cooldown.max(1))),
            stance: ability.stance,
        });
    }

    /// How it holds itself because of its last shot, until it can fire again.
    pub(crate) fn firing(&self, now: Tick) -> Option<StanceId> {
        self.fired
            .filter(|fired| now < fired.until)
            .map(|fired| fired.stance)
    }

    /// Goes out if no health is left: it stays where it is.
    pub(crate) fn fall(&mut self, now: Tick) {
        if self.life.fall(now) {
            self.pose.velocity = Vec3::default();
            self.waiting.clear();
            self.fired = None;
        }
    }

    pub(crate) fn get_up(&mut self, pose: Pose, now: Tick) {
        self.aims_anew(now);
        self.pose = pose;
        self.life = Life::FULL;
    }

    /// What it is, in its own stance: the one that it asks for and can have, not that of a shot.
    pub(crate) fn state(&self, id: EntityId, universe: Option<&dyn Universe>) -> EntityState {
        let stance = match universe {
            Some(universe) if self.life.is_up() => universe.player_stance(self.wish.stance()),
            Some(_) | None => StanceId::default(),
        };
        EntityState {
            id,
            kind: universe.map_or_else(KindId::default, Universe::player),
            stance,
            health: self.life.health(),
            position: self.pose.position,
            velocity: self.pose.velocity,
            heading: self.pose.heading,
            lean: Lean::default(),
            aboard: None,
        }
    }

    pub(crate) fn controlled(&self) -> Controlled {
        Controlled {
            connection: self.number.0,
            sequence: self.number.1,
            shot: self.answered,
            placed: None,
        }
    }
}
