//! What the zone keeps of one player.

use worldsim_core::{
    EntityId, EntityState, KindId, ShotNumber, StanceId, Tick, Universe, Vec3, Wish,
};

use crate::{
    Input,
    harm::Life,
    simulation::{Controlled, Pose},
};

pub(crate) struct Player {
    pub(crate) pose: Pose,
    pub(crate) wish: Wish,
    /// Of the last packet taken: connection, then sequence.
    pub(crate) number: (u64, u32),
    pub(crate) heard: Tick,
    pub(crate) life: Life,
}

impl Player {
    pub(crate) fn new(input: &Input, pose: Pose, now: Tick) -> Self {
        Self {
            pose,
            wish: input.wish,
            number: input.number(),
            heard: now,
            life: Life::FULL,
        }
    }

    /// Goes out if no health is left: it stays where it is.
    pub(crate) fn fall(&mut self, now: Tick) {
        if self.life.fall(now) {
            self.pose.velocity = Vec3::default();
        }
    }

    pub(crate) fn get_up(&mut self, pose: Pose) {
        self.pose = pose;
        self.life = Life::FULL;
    }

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
        }
    }

    pub(crate) fn controlled(&self) -> Controlled {
        Controlled {
            connection: self.number.0,
            sequence: self.number.1,
            shot: ShotNumber::default(),
        }
    }
}
