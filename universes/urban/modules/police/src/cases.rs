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
/// A suspect lost and found again twice in this time is hunted, counted from the sighting before the first
/// loss. It is less than what a new instance reads again, so that it finds the same.
const SLIPPERY: Duration = Duration::from_mins(5);
/// The level of an open case is noted in the stream again after this long. `proofs/case-level`: this and an outage must
/// fit in what a new instance reads again.
const NOTED_EVERY: Duration = Duration::from_mins(5);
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
    /// Who told of the newest sighting.
    pub(crate) reporter: CharacterId,
    /// Since when officers have seen the suspect without losing them, and the last time.
    seen_by_officers: Option<(Timestamp, Timestamp)>,
    /// The last time that officers saw the suspect before they lost them, if they have found them again since.
    lost: Option<Timestamp>,
    /// The highest level noted in the stream, and the time of the newest sighting then.
    noted: Option<(Level, Timestamp)>,
    caught: Option<Timestamp>,
}

impl Case {
    pub(crate) fn is_open(&self, now: Timestamp) -> bool {
        self.caught.is_none() && since(now, self.sighting.seen_at) <= self.level.gives_up()
    }

    /// Whether the stream must hear how bad the case is: a new instance may not read again what made it so. It opens a
    /// case as reported by itself.
    pub(crate) fn needs_note(&self, now: Timestamp) -> bool {
        self.is_open(now)
            && self.level > Level::Reported
            && self
                .noted
                .is_none_or(|(level, at)| level < self.level || since(now, at) >= NOTED_EVERY)
    }

    /// Other officers may not know yet that a suspect was caught, so what they say is about the same case. A new
    /// offence is not.
    fn takes(&self, clue: &Clue) -> bool {
        let sighting = &clue.sighting;
        let gap = since(sighting.seen_at, self.sighting.seen_at);
        self.sighting.look == sighting.look
            && self.sighting.kind == sighting.kind
            && !(self.caught.is_some() && matches!(clue.says, Says::Offence { .. }))
            && gap <= self.level.gives_up()
            && distance(self.sighting.position, sighting.position)
                <= NEAR + SPEED * gap.as_secs_f32()
    }

    fn add(&mut self, key: ClueKey, clue: &Clue) {
        self.sighting = clue.sighting;
        self.newest = key;
        self.reporter = clue.reporter;
        self.level = self.level.max(clue.level);
        if clue.says.is_note() {
            self.noted = self.noted.max(Some((clue.level, clue.sighting.seen_at)));
            return;
        }
        self.reports += 1;
        if clue.says == Says::Caught {
            self.caught.get_or_insert(clue.sighting.seen_at);
        }
        if !clue.says.by_officer() {
            return;
        }
        let at = clue.sighting.seen_at;
        let (mut first, last) = self.seen_by_officers.unwrap_or((at, at));
        if since(at, last) >= LOST_AFTER {
            first = at;
            if self
                .lost
                .is_some_and(|before| since(at, before) <= SLIPPERY)
            {
                self.level = Level::Manhunt;
            }
            self.lost = Some(last);
        }
        self.seen_by_officers = Some((first, at));
        if since(at, first) >= HUNTED_FOR {
            self.level = Level::Manhunt;
        }
    }
}

/// What an event tells the police.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Says {
    /// An officer is there.
    OnPatrol,
    /// The suspect does something wrong at that moment, so it is not about a case that is over.
    Offence { to_officer: bool },
    /// An officer sees the suspect, who does nothing wrong.
    Suspect,
    /// An officer caught the suspect, so the case is over.
    Caught,
    /// The police itself, to remember how bad a case is.
    Note(Level),
}

impl Says {
    /// What a case starts at. `None` if this says nothing about a suspect.
    pub fn level(self) -> Option<Level> {
        match self {
            Self::OnPatrol => None,
            Self::Offence { to_officer: false } => Some(Level::Reported),
            Self::Offence { to_officer: true } | Self::Suspect | Self::Caught => {
                Some(Level::Confirmed)
            }
            Self::Note(level) => Some(level),
        }
    }

    pub fn by_officer(self) -> bool {
        match self {
            Self::OnPatrol | Self::Suspect | Self::Caught => true,
            Self::Offence { to_officer } => to_officer,
            Self::Note(_) => false,
        }
    }

    pub fn is_note(self) -> bool {
        matches!(self, Self::Note(_))
    }
}

/// When a sighting happened, whether it is a note, then which event told it. A note comes after what it is about.
pub(crate) type ClueKey = (Timestamp, bool, EventId);

/// One sighting that an event told.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Clue {
    pub sighting: Sighting,
    pub reporter: CharacterId,
    pub says: Says,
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
                number: CaseNumber(key.2.0),
                sighting: clue.sighting,
                reports: 0,
                level: clue.level,
                opened: clue.sighting.seen_at,
                officers: Vec::new(),
                newest: key,
                reporter: clue.reporter,
                seen_by_officers: None,
                lost: None,
                noted: None,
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
