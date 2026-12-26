//! The police of the town, a slow module. It groups what witnesses and officers report into cases, and sends officers to
//! search around the newest sighting.
//!
//! Its memory is the stream: it keeps nothing on disk. A new instance reads the last [`Police::REMEMBERS`] again, its own
//! intentions included, and sends nothing until it has caught up. How bad a case is can come from longer ago, so it notes
//! it in the stream, as events of its own.

mod cases;
mod errands;

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

pub use cases::{Case, CaseNumber, Level};
use cases::{Clue, ClueKey, Grouped, Says, distance, group, since};
use errands::{MODULE, Search, errand, note};
use worldsim_world_messages::{
    CLOCK_GAP, CharacterId, Event, EventId, EventType, Filter, Intention, IntentionId, Lifetime,
    OpenIntentions, Outcome, Position, Report, Timestamp, WorldBus, WorldMessage, WorldNews,
};

/// The types of events that the police listens to. A new kind of offence is one row.
const TOPICS: [(&str, Says); 8] = [
    ("on_patrol", Says::OnPatrol),
    ("weapon_reported", Says::Offence { to_officer: false }),
    ("weapon_seen", Says::Offence { to_officer: true }),
    ("suspect_seen", Says::Suspect),
    ("suspect_caught", Says::Caught),
    ("officer_hurt", Says::Offence { to_officer: true }),
    ("case_confirmed", Says::Note(Level::Confirmed)),
    ("case_hunted", Says::Note(Level::Manhunt)),
];

/// An officer not heard from for this long is forgotten.
const FORGET_OFFICER_AFTER: Duration = Duration::from_secs(30);

struct Officer {
    /// `None` when only an errand sent before the restart tells that it exists.
    position: Option<Position>,
    heard_at: Timestamp,
}

pub struct Police {
    started: Timestamp,
    now: Timestamp,
    asked: bool,
    caught_up: bool,
    open: OpenIntentions,
    /// The events already taken in, with when. The bus can give one twice.
    events: BTreeMap<EventId, Timestamp>,
    clues: BTreeMap<ClueKey, Clue>,
    /// As of the last run, closed ones included.
    cases: Vec<Case>,
    officers: BTreeMap<CharacterId, Officer>,
    searches: BTreeMap<IntentionId, Search>,
    /// Outcomes that came before their intention, with when. Some are those of other modules.
    early: BTreeMap<IntentionId, Timestamp>,
    unreadable: u64,
}

impl Police {
    /// How far back a new instance reads the stream.
    pub const REMEMBERS: Duration = Lifetime::MAX;

    /// What the module listens to.
    pub fn filters() -> Vec<Filter> {
        TOPICS
            .iter()
            .filter_map(|(name, _)| EventType::new(*name).ok())
            .map(|event_type| Filter::events(&event_type))
            .chain([Filter::intentions(), Filter::outcomes()])
            .collect()
    }

    pub fn new(now: Timestamp) -> Self {
        Self {
            started: now,
            now,
            asked: false,
            caught_up: false,
            open: OpenIntentions::default(),
            events: BTreeMap::new(),
            clues: BTreeMap::new(),
            cases: Vec::new(),
            officers: BTreeMap::new(),
            searches: BTreeMap::new(),
            early: BTreeMap::new(),
            unreadable: 0,
        }
    }

    /// Takes what came, acknowledges it, then decides. Call it a few times per second.
    pub fn run(&mut self, bus: &mut impl WorldBus, now: Timestamp) {
        self.now = now;
        if !self.asked || self.open.is_overdue(now) {
            self.asked = true;
            bus.catch_up(now);
        }
        while let Some(news) = bus.receive() {
            match news {
                WorldNews::Message { delivery, message } => {
                    self.hear(message);
                    bus.acknowledge(delivery);
                }
                WorldNews::CaughtUp(caught_up) => {
                    self.caught_up = true;
                    for id in self.open.close_silent(caught_up) {
                        if let Some(sent) = self.searches.get_mut(&id) {
                            sent.ended = true;
                        }
                    }
                }
                WorldNews::Stored(_) => {}
                WorldNews::Refused { .. } => self.unreadable += 1,
            }
        }
        self.forget();
        let mut grouped = self.group();
        if self.caught_up {
            self.send(bus, &mut grouped);
        }
        self.remember(grouped);
        if self.caught_up {
            self.note(bus);
        }
    }

    /// The open cases, in the order in which they opened.
    pub fn cases(&self) -> impl Iterator<Item = &Case> {
        self.cases.iter().filter(|case| case.is_open(self.now))
    }

    /// Whether it has read what the bus held when it started. Before that, its cases are still being rebuilt and it sends
    /// nothing.
    pub fn is_caught_up(&self) -> bool {
        self.caught_up
    }

    /// How many messages or bodies did not decode.
    pub fn unreadable(&self) -> u64 {
        self.unreadable
    }

    fn hear(&mut self, message: WorldMessage) {
        match message {
            WorldMessage::Event(event) => self.hear_event(&event),
            WorldMessage::Intention(intention) => self.hear_intention(&intention),
            WorldMessage::Outcome(outcome) => self.hear_outcome(&outcome),
        }
    }

    fn hear_event(&mut self, event: &Event) {
        let name = event.event_type.name().as_str();
        let Some(&(_, says)) = TOPICS.iter().find(|(topic, _)| *topic == name) else {
            return;
        };
        if self.events.insert(event.id, self.now).is_some() {
            return;
        }
        let Ok(report) = Report::decode(&event.body) else {
            self.unreadable += 1;
            return;
        };
        let latest = self.now.after(CLOCK_GAP);
        let sighting = report
            .sighting
            .filter(|sighting| sighting.seen_at <= latest);
        if let (Some(level), Some(sighting)) = (says.level(), sighting) {
            let clue = Clue {
                sighting,
                reporter: report.character,
                says,
                level,
            };
            self.clues
                .insert((sighting.seen_at, says.is_note(), event.id), clue);
        }
        if says.by_officer() {
            // An event says no time of its own. Without a sighting, one read while catching up can be minutes old, and
            // a live officer speaks again soon.
            let heard_at = match sighting {
                Some(sighting) => Some(sighting.seen_at.min(self.now)),
                None => self.caught_up.then_some(self.now),
            };
            if let Some(heard_at) = heard_at {
                self.hear_officer(report.character, event.position, heard_at);
            }
        }
    }

    fn hear_officer(&mut self, id: CharacterId, position: Position, heard_at: Timestamp) {
        let officer = self.officers.entry(id).or_insert(Officer {
            position: None,
            heard_at,
        });
        if officer.position.is_none() || heard_at >= officer.heard_at {
            officer.position = Some(position);
            officer.heard_at = officer.heard_at.max(heard_at);
        }
    }

    fn hear_intention(&mut self, intention: &Intention) {
        if intention.module.as_str() != MODULE || self.searches.contains_key(&intention.id) {
            return;
        }
        let Some(sent) = Search::read(intention) else {
            self.unreadable += 1;
            return;
        };
        if !self.caught_up {
            // Sent before this instance started: its officer is taken as there, until it speaks or is forgotten.
            self.officers.entry(sent.officer).or_insert(Officer {
                position: None,
                heard_at: self.started,
            });
        }
        self.record(intention.id, sent);
    }

    /// An intention is open from when it is read or published, whichever comes first.
    fn record(&mut self, id: IntentionId, mut sent: Search) {
        if self.early.remove(&id).is_some() {
            sent.ended = true;
        } else {
            self.open.open(id, sent.deadline);
        }
        self.searches.insert(id, sent);
    }

    fn hear_outcome(&mut self, outcome: &Outcome) {
        if self.open.hear(outcome).is_some() {
            if let Some(sent) = self.searches.get_mut(&outcome.intention) {
                sent.ended = true;
            }
        } else if !self.searches.contains_key(&outcome.intention) {
            self.early.insert(outcome.intention, self.now);
        }
    }

    fn forget(&mut self) {
        let now = self.now;
        let recent = |at: Timestamp| since(now, at) <= Self::REMEMBERS;
        self.events.retain(|_, at| recent(*at));
        self.early.retain(|_, at| recent(*at));
        self.searches.retain(|_, sent| recent(sent.sent_at));
        self.officers
            .retain(|_, officer| since(now, officer.heard_at) < FORGET_OFFICER_AFTER);
    }

    /// Where the sighting of an intention ended up.
    fn case_of(&self, sent: &Search, grouped: &Grouped) -> Option<usize> {
        let at = sent.sighting.seen_at;
        self.clues
            .range((at, false, EventId(0))..=(at, true, EventId(u128::MAX)))
            .find(|(_, clue)| clue.sighting == sent.sighting)
            .and_then(|(key, _)| grouped.case_of.get(key).copied())
    }

    fn group(&self) -> Grouped {
        let mut grouped = group(&self.clues);
        // The number that officers were last sent with stays, even if an older sighting came late, or if the first one
        // is too old to be read again.
        let mut newest_first: Vec<(&IntentionId, &Search)> = self.searches.iter().collect();
        newest_first.sort_by_key(|(id, sent)| Reverse((sent.sent_at, **id)));
        let mut taken = BTreeSet::new();
        let mut named = BTreeSet::new();
        for (_, sent) in newest_first {
            if let Some(number) = sent.number
                && let Some(index) = self.case_of(sent, &grouped)
                && !named.contains(&index)
                && taken.insert(number)
            {
                grouped.cases[index].number = number;
                named.insert(index);
            }
        }
        for (index, case) in grouped.cases.iter_mut().enumerate() {
            if named.contains(&index) {
                continue;
            }
            while !taken.insert(case.number) {
                case.number = CaseNumber(case.number.0.wrapping_add(1));
            }
        }
        grouped
    }

    /// Keeps the wanted number of officers on each open case, the worst and oldest first. An officer is on one case at
    /// most, and no case takes one from another.
    fn send(&mut self, bus: &mut impl WorldBus, grouped: &mut Grouped) {
        let now = self.now;
        let mut order: Vec<usize> = (0..grouped.cases.len())
            .filter(|&index| grouped.cases[index].is_open(now))
            .collect();
        order.sort_by_key(|&index| {
            let case = &grouped.cases[index];
            (Reverse(case.level), case.opened, case.number)
        });

        // The newest errand of each officer, and the case that it is about.
        let mut newest: BTreeMap<CharacterId, (Timestamp, IntentionId)> = BTreeMap::new();
        for (&id, sent) in &self.searches {
            let entry = newest.entry(sent.officer).or_insert((sent.sent_at, id));
            *entry = (*entry).max((sent.sent_at, id));
        }
        let mut current: BTreeMap<CharacterId, (usize, Search)> = BTreeMap::new();
        for (officer, (_, id)) in newest {
            let Some(&sent) = self.searches.get(&id) else {
                continue;
            };
            let index = self.case_of(&sent, grouped).or_else(|| {
                let number = sent.number?;
                grouped.cases.iter().position(|case| case.number == number)
            });
            if let Some(index) = index {
                current.insert(officer, (index, sent));
            }
        }

        let mut crews: BTreeMap<usize, Vec<CharacterId>> = BTreeMap::new();
        let mut busy = BTreeSet::new();
        for (&officer, &(index, _)) in &current {
            if !self.officers.contains_key(&officer) || !grouped.cases[index].is_open(now) {
                continue;
            }
            let crew = crews.entry(index).or_default();
            if crew.len() < grouped.cases[index].level.officers() {
                crew.push(officer);
                busy.insert(officer);
            }
        }

        for index in order {
            let case = &grouped.cases[index];
            let mut crew = crews.remove(&index).unwrap_or_default();
            let target = case.sighting.position;
            let mut free: Vec<(f32, CharacterId)> = self
                .officers
                .iter()
                .filter(|(id, _)| !busy.contains(*id))
                .filter_map(|(&id, officer)| Some((distance(officer.position?, target), id)))
                .collect();
            free.sort_by(|(one, first), (other, second)| {
                one.total_cmp(other).then(first.cmp(second))
            });
            let missing = case.level.officers().saturating_sub(crew.len());
            for (_, officer) in free.into_iter().take(missing) {
                crew.push(officer);
                busy.insert(officer);
            }
            crew.sort_unstable();
            for &officer in &crew {
                let needs_one = match current.get(&officer) {
                    Some((on, sent)) if *on == index => sent.is_stale(case, now),
                    _ => true,
                };
                if needs_one {
                    self.publish(bus, case, officer);
                }
            }
            grouped.cases[index].officers = crew;
        }
    }

    /// Notes in the stream how bad the open cases are, for the next instance.
    fn note(&mut self, bus: &mut impl WorldBus) {
        let notes: Vec<Event> = self
            .cases
            .iter()
            .filter(|case| case.needs_note(self.now))
            .filter_map(|case| {
                let (name, _) = TOPICS
                    .iter()
                    .find(|(_, says)| *says == Says::Note(case.level))?;
                note(case, name)
            })
            .collect();
        for event in notes {
            if bus.publish(&WorldMessage::Event(event.clone())).is_ok() {
                self.hear_event(&event);
            }
        }
    }

    fn publish(&mut self, bus: &mut impl WorldBus, case: &Case, officer: CharacterId) {
        let Some(intention) = errand(case, officer, self.now) else {
            return;
        };
        // An ID is never used twice.
        if self.searches.contains_key(&intention.id) {
            return;
        }
        if let Some(sent) = Search::read(&intention)
            && bus
                .publish(&WorldMessage::Intention(intention.clone()))
                .is_ok()
        {
            self.record(intention.id, sent);
        }
    }

    /// Keeps the cases for [`cases`](Self::cases), and drops what is too old to matter.
    fn remember(&mut self, grouped: Grouped) {
        let Grouped { mut cases, case_of } = grouped;
        let now = self.now;
        // While it catches up, a case can still miss the news that the suspect was caught.
        for case in cases
            .iter()
            .filter(|case| self.caught_up && case.is_open(now))
        {
            // A level never goes down, even if a late sighting shows that a suspect was never lost.
            if let Some(clue) = self.clues.get_mut(&case.newest) {
                clue.level = clue.level.max(case.level);
            }
        }
        // Long closed. A case goes whole, so that what is left groups as before.
        let old = |case: &Case| since(now, case.sighting.seen_at) > Self::REMEMBERS;
        self.clues.retain(|key, _| !old(&cases[case_of[key]]));
        cases.retain(|case| !old(case));
        self.cases = cases;
    }
}
