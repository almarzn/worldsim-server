//! What the police sends: who goes after what, when to send again, and its notes about the cases.

use std::time::Duration;

use worldsim_world_messages::{
    CharacterId, Errand, Event, EventId, EventType, Intention, IntentionId, IntentionType,
    Lifetime, MARGIN, Name, Report, Sighting, Timestamp,
};

use crate::cases::{Case, CaseNumber, distance, since};

/// The name of the module, in its intentions.
pub(crate) const MODULE: &str = "police";
const SEARCH: &str = "search";
const LIFETIME: Duration = Duration::from_secs(45);
/// A newest sighting farther than this from the one an officer has is worth a new errand, in meters.
const MOVED: f32 = 15.0;
/// At most one errand per officer and case in this time.
const NOT_BEFORE: Duration = Duration::from_secs(5);
/// With less useful time than this left, the errand is sent again.
const ALMOST_OVER: Duration = Duration::from_secs(5);
/// The area to search around a sighting, in meters, and how it grows each second.
const RADIUS: f32 = 20.0;
const RADIUS_PER_SECOND: f32 = 3.0;
const LARGEST_RADIUS: f32 = 120.0;

/// One intention of the police, as published or as read back.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Search {
    pub officer: CharacterId,
    pub sent_at: Timestamp,
    pub deadline: Timestamp,
    pub number: Option<CaseNumber>,
    pub sighting: Sighting,
    pub ended: bool,
}

impl Search {
    /// `None` if the body says nothing that makes sense.
    pub fn read(intention: &Intention) -> Option<Self> {
        let errand = Errand::decode(&intention.body).ok()?;
        let number = intention
            .about
            .as_str()
            .strip_prefix("case-")
            .and_then(|number| number.parse().ok())
            .map(CaseNumber);
        Some(Self {
            officer: intention.character,
            sent_at: intention.sent_at,
            deadline: intention.deadline(),
            number,
            sighting: errand.sighting,
            ended: false,
        })
    }

    /// Whether an officer whose newest errand is this one needs another for the same case.
    pub fn is_stale(&self, case: &Case, now: Timestamp) -> bool {
        since(now, self.sent_at) >= NOT_BEFORE
            && (self.ended
                || distance(case.sighting.position, self.sighting.position) > MOVED
                || now.after(ALMOST_OVER) > self.deadline.before(MARGIN))
    }
}

/// The errand that sends `officer` after the suspect of `case`. `None` only if a constant here is wrong.
pub(crate) fn errand(case: &Case, officer: CharacterId, now: Timestamp) -> Option<Intention> {
    let age = since(now, case.sighting.seen_at).as_secs_f32();
    let body = Errand {
        sighting: case.sighting,
        radius: (RADIUS + RADIUS_PER_SECOND * age).min(LARGEST_RADIUS),
    };
    Some(Intention {
        id: id_of(case.number, officer, now),
        module: Name::new(MODULE).ok()?,
        intention_type: IntentionType {
            name: Name::new(SEARCH).ok()?,
            lifetime: Lifetime::new(LIFETIME).ok()?,
        },
        about: Name::new(case.number.to_string()).ok()?,
        character: officer,
        sent_at: now,
        body: body.encode(),
    })
}

/// The event that repeats the newest sighting of `case` under the name of its level.
pub(crate) fn note(case: &Case, topic: &str) -> Option<Event> {
    let report = Report {
        character: case.reporter,
        sighting: Some(case.sighting),
    };
    Some(Event {
        id: EventId(hash(
            topic
                .bytes()
                .chain(case.number.0.to_be_bytes())
                .chain(case.sighting.seen_at.0.to_be_bytes()),
        )),
        event_type: EventType::new(topic).ok()?,
        about: Name::new(case.number.to_string()).ok()?,
        position: case.sighting.position,
        body: report.encode(),
    })
}

fn id_of(case: CaseNumber, officer: CharacterId, sent_at: Timestamp) -> IntentionId {
    let bytes = MODULE
        .bytes()
        .chain(case.0.to_be_bytes())
        .chain(officer.0.to_be_bytes())
        .chain(sent_at.0.to_be_bytes());
    IntentionId(hash(bytes))
}

/// FNV-1a over what tells one message from another. No randomness (rule 23).
fn hash(bytes: impl Iterator<Item = u8>) -> u128 {
    const OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;
    bytes.fold(OFFSET, |hash, byte| {
        (hash ^ u128::from(byte)).wrapping_mul(PRIME)
    })
}
