//! Sightings grouped into cases.
//!
//! The cases are computed from all the sightings, taken in the order in which they happened. So the order in which they
//! arrived changes nothing, and a new instance that reads the same ones has the same cases.

use std::{collections::BTreeMap, fmt, time::Duration};

use worldsim_world_messages::{CharacterId, EventId, Position, Sighting, Timestamp};

/// How serious a case is. It never goes down while the case is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Reported,
    Confirmed,
    Manhunt,
}

struct Row {
    officers: usize,
    /// Without a newer sighting for longer than this, the case is closed.
    gives_up: Duration,
}

/// One row per level, in the order of the variants.
const LEVELS: [Row; 3] = [
    Row {
        officers: 2,
        gives_up: Duration::from_secs(45),
    },
    Row {
        officers: 4,
        gives_up: Duration::from_secs(60),
    },
    Row {
        officers: 8,
        gives_up: Duration::from_secs(120),
    },
];

impl Level {
    pub fn officers(self) -> usize {
        LEVELS[self as usize].officers
    }

    pub fn gives_up(self) -> Duration {
        LEVELS[self as usize].gives_up
    }
}

/// Officers who go on seeing a suspect for this long are on a manhunt.
const HUNTED_FOR: Duration = Duration::from_secs(60);
/// No officer saw the suspect for this long: they had lost them.
const LOST_AFTER: Duration = Duration::from_secs(10);
/// A suspect found this many times after being lost is hunted.
const FOUND_AGAIN: u32 = 2;
/// How far apart two sightings of one suspect can be, in meters, plus [`SPEED`] for each second between them.
const NEAR: f32 = 30.0;
/// Meters per second.
const SPEED: f32 = 8.0;

/// The same after a restart, as far as possible: it comes from the event that opened the case, or from the intentions
/// already sent about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CaseNumber(pub u128);

impl fmt::Display for CaseNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "case-{}", self.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Case {
    pub number: CaseNumber,
    /// The newest one.
    pub sighting: Sighting,
    /// How many sightings it holds.
    pub reports: usize,
    pub level: Level,
    /// When its first sighting happened.
    pub opened: Timestamp,
    /// Those sent after the suspect, by ID.
    pub officers: Vec<CharacterId>,
    pub(crate) newest: ClueKey,
    /// The first and the last time that an officer saw the suspect.
    seen_by_officers: Option<(Timestamp, Timestamp)>,
    found_again: u32,
    caught: Option<Timestamp>,
}

impl Case {
    pub(crate) fn is_open(&self, now: Timestamp) -> bool {
        self.caught.is_none() && since(now, self.sighting.seen_at) <= self.level.gives_up()
    }

    /// Other officers may not know yet that a suspect was caught, so what they say is about the same case. A new
    /// offence is not.
    fn takes(&self, clue: &Clue) -> bool {
        let sighting = &clue.sighting;
        let gap = since(sighting.seen_at, self.sighting.seen_at);
        self.sighting.look == sighting.look
            && self.sighting.kind == sighting.kind
            && !(self.caught.is_some() && clue.offence)
            && gap <= self.level.gives_up()
            && distance(self.sighting.position, sighting.position)
                <= NEAR + SPEED * gap.as_secs_f32()
    }

    fn add(&mut self, key: ClueKey, clue: &Clue) {
        self.reports += 1;
        self.sighting = clue.sighting;
        self.newest = key;
        self.level = self.level.max(clue.level);
        if clue.ends {
            self.caught.get_or_insert(clue.sighting.seen_at);
        }
        if !clue.by_officer {
            return;
        }
        let at = clue.sighting.seen_at;
        let (first, last) = self.seen_by_officers.unwrap_or((at, at));
        if since(at, last) >= LOST_AFTER {
            self.found_again += 1;
        }
        self.seen_by_officers = Some((first, at));
        if since(at, first) >= HUNTED_FOR || self.found_again >= FOUND_AGAIN {
            self.level = Level::Manhunt;
        }
    }
}

/// When a sighting happened, then which event told it.
pub(crate) type ClueKey = (Timestamp, EventId);

/// One sighting that an event told.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Clue {
    pub sighting: Sighting,
    pub by_officer: bool,
    pub offence: bool,
    pub ends: bool,
    /// What the topic starts a case at, then the highest level that its case had when it was the newest.
    pub level: Level,
}

pub(crate) struct Grouped {
    /// In the order in which they opened.
    pub cases: Vec<Case>,
    /// The index in `cases` of each clue.
    pub case_of: BTreeMap<ClueKey, usize>,
}

/// Each sighting joins the nearest case that takes it, or opens one. A case that is over comes last.
pub(crate) fn group(clues: &BTreeMap<ClueKey, Clue>) -> Grouped {
    let mut cases: Vec<Case> = Vec::new();
    let mut case_of = BTreeMap::new();
    for (&key, clue) in clues {
        let position = clue.sighting.position;
        let nearest = cases
            .iter()
            .enumerate()
            .filter(|(_, case)| case.takes(clue))
            .min_by(|(_, one), (_, other)| {
                let over = one.caught.is_some().cmp(&other.caught.is_some());
                over.then_with(|| {
                    distance(one.sighting.position, position)
                        .total_cmp(&distance(other.sighting.position, position))
                })
            })
            .map(|(index, _)| index);
        let index = nearest.unwrap_or_else(|| {
            cases.push(Case {
                number: CaseNumber(key.1.0),
                sighting: clue.sighting,
                reports: 0,
                level: clue.level,
                opened: clue.sighting.seen_at,
                officers: Vec::new(),
                newest: key,
                seen_by_officers: None,
                found_again: 0,
                caught: None,
            });
            cases.len() - 1
        });
        cases[index].add(key, clue);
        case_of.insert(key, index);
    }
    Grouped { cases, case_of }
}

/// How long `later` is after `earlier`, and nothing if it is not.
pub(crate) fn since(later: Timestamp, earlier: Timestamp) -> Duration {
    Duration::from_millis(later.0.saturating_sub(earlier.0))
}

/// In meters.
pub(crate) fn distance(one: Position, other: Position) -> f32 {
    let (x, y, z) = (
        one.x() - other.x(),
        one.y() - other.y(),
        one.z() - other.z(),
    );
    (x * x + y * y + z * z).sqrt()
}
