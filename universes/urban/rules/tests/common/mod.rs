//! What the tests of the witnesses and the officers share.

#![expect(
    clippy::unwrap_used,
    reason = "clippy only allows it inside a test, and these helpers serve tests"
)]
#![allow(dead_code, reason = "each test uses a part of it")]

use worldsim_core::{
    EntityId, EntityState, Health, KindId, StanceId, TICKS_PER_SECOND, TopicId, Vec3, Word,
};
use worldsim_urban_rules::{KINDS, STANCES, TOPICS};

pub const SECOND: u64 = TICKS_PER_SECOND;

fn number(names: &[&str], wanted: &str) -> u16 {
    u16::try_from(names.iter().position(|&name| name == wanted).unwrap()).unwrap()
}

pub fn stance(name: &str) -> StanceId {
    StanceId(number(&STANCES, name))
}

pub fn kind(name: &str) -> KindId {
    KindId(number(&KINDS, name))
}

pub fn topic(name: &str) -> TopicId {
    TopicId(number(&TOPICS, name))
}

pub fn body(id: u64, kind_name: &str, stance_name: &str, x: f32) -> EntityState {
    EntityState {
        id: EntityId(id),
        kind: kind(kind_name),
        stance: stance(stance_name),
        health: Health::FULL,
        position: Vec3::new(x, 0.0, 0.0),
        velocity: Vec3::default(),
        heading: 0.5,
    }
}

/// A player with a weapon in plain sight, `x` meters east.
pub fn armed(id: u64, x: f32) -> EntityState {
    body(id, "player", "armed", x)
}

/// Whether a word is news of this topic.
pub fn is(word: &Word, name: &str) -> bool {
    matches!(word, Word::News { topic: said, .. } if *said == topic(name))
}
