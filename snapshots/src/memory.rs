use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    rc::Rc,
    time::Duration,
};

use worldsim_core::{EntityId, ZoneId};

use crate::{Answer, Drawn, LEASE_LASTS, Question, Record, Store, Verdict, load, save, take};

/// The store of every program, in memory. Same calls, same run (rule 23).
///
/// Nothing moves on its own: each call to [`advance`](Self::advance) answers what was asked before.
#[derive(Clone, Default)]
pub struct MemorySnapshots(Rc<RefCell<Snapshots>>);

#[derive(Default)]
struct Snapshots {
    now: Duration,
    last_desk: u64,
    drawn: Option<Drawn>,
    records: BTreeMap<EntityId, Record>,
    /// Who has each zone, and since when.
    leases: BTreeMap<ZoneId, (u64, Duration)>,
    desks: BTreeMap<u64, Desk>,
}

/// What one program has asked, and what it has not read yet.
#[derive(Default)]
struct Desk {
    cut: bool,
    questions: VecDeque<Question>,
    answers: VecDeque<Answer>,
}

/// One program's connection. Dropping it is how a program dies.
pub struct MemoryStore {
    snapshots: MemorySnapshots,
    desk: u64,
}

impl MemorySnapshots {
    pub fn store(&self) -> MemoryStore {
        let mut snapshots = self.0.borrow_mut();
        snapshots.last_desk += 1;
        let desk = snapshots.last_desk;
        snapshots.desks.insert(desk, Desk::default());
        MemoryStore {
            snapshots: self.clone(),
            desk,
        }
    }

    pub fn record(&self, entity: EntityId) -> Option<Record> {
        self.0.borrow().records.get(&entity).cloned()
    }

    /// The last map that someone drew.
    pub fn drawn(&self) -> Option<Drawn> {
        self.0.borrow().drawn.clone()
    }

    /// Answers every question of the programs that are not cut off. `now` is the time on the clock of the store.
    pub fn advance(&self, now: Duration) {
        let mut snapshots = self.0.borrow_mut();
        snapshots.now = now;
        let mut desks = std::mem::take(&mut snapshots.desks);
        for (&number, desk) in desks.iter_mut().filter(|(_, desk)| !desk.cut) {
            for question in std::mem::take(&mut desk.questions) {
                snapshots.settle(number, question, &mut desk.answers);
            }
        }
        snapshots.desks = desks;
    }
}

impl MemoryStore {
    /// Draws the first map. It counts at once. Nothing happens if there is one.
    pub fn draw_first(&self, map: &[u8]) {
        let mut snapshots = self.snapshots.0.borrow_mut();
        let first = Drawn {
            number: 1,
            at: snapshots.now,
            map: map.into(),
            before: map.into(),
        };
        snapshots.drawn.get_or_insert(first);
    }

    /// While it is cut off, its questions wait, except those for a lease, which are lost.
    pub fn cut_off(&self, cut: bool) {
        if let Some(desk) = self.snapshots.0.borrow_mut().desks.get_mut(&self.desk) {
            desk.cut = cut;
        }
    }
}

impl Store for MemoryStore {
    fn ask(&mut self, question: Question) {
        if let Some(desk) = self.snapshots.0.borrow_mut().desks.get_mut(&self.desk)
            && !(desk.cut && matches!(question, Question::Hold { .. }))
        {
            desk.questions.push_back(question);
        }
    }

    fn answer(&mut self) -> Option<Answer> {
        let mut snapshots = self.snapshots.0.borrow_mut();
        snapshots.desks.get_mut(&self.desk)?.answers.pop_front()
    }
}

impl Drop for MemoryStore {
    fn drop(&mut self) {
        self.snapshots.0.borrow_mut().desks.remove(&self.desk);
    }
}

impl Snapshots {
    fn settle(&mut self, desk: u64, question: Question, answers: &mut VecDeque<Answer>) {
        match question {
            Question::Hold { zone, number } => {
                let now = self.now;
                let free = self
                    .leases
                    .get(&zone)
                    .is_none_or(|&(by, at)| by == desk || now.saturating_sub(at) >= LEASE_LASTS);
                if free {
                    self.leases.insert(zone, (desk, now));
                }
                answers.push_back(if free {
                    Answer::Held {
                        number,
                        at: now,
                        drawn: self.drawn.clone(),
                    }
                } else {
                    Answer::NotHeld { number }
                });
            }
            Question::Take { entity, record } => {
                let verdict = take(self.records.get(&entity), &record);
                let taken = self.write(entity, verdict).is_some();
                let stored = self.records.get(&entity).unwrap_or(&record);
                answers.push_back(if taken {
                    Answer::Taken { entity }
                } else {
                    Answer::Refused {
                        entity,
                        zone: stored.zone,
                        epoch: stored.epoch,
                    }
                });
            }
            Question::Save { entity, record } => {
                let verdict = save(self.records.get(&entity), &record);
                let done = self.write(entity, verdict).is_some();
                answers.push_back(Answer::Saved { entity, done });
            }
            Question::Load { entity, zone } => {
                let verdict = load(self.records.get(&entity), zone);
                answers.push_back(match self.write(entity, verdict) {
                    Some(record) => Answer::Loaded { entity, record },
                    None => Answer::NotLoaded { entity },
                });
            }
            Question::Find { entity } => {
                let zone = self.records.get(&entity).map(|record| record.zone);
                answers.push_back(Answer::Found { entity, zone });
            }
            Question::Draw { after, map, now } => {
                let last = self.drawn.as_ref();
                let last = last.filter(|last| last.lets_draw(after, now));
                let next = last.map(|last| Drawn {
                    number: last.number + 1,
                    at: self.now,
                    map: map.into(),
                    before: last.map.clone(),
                });
                answers.push_back(Answer::Drawn {
                    done: next.is_some(),
                });
                self.drawn = next.or(self.drawn.take());
            }
            Question::LoadAll { zone } => {
                let entities: Vec<EntityId> = self.records.keys().copied().collect();
                for entity in entities {
                    let verdict = load(self.records.get(&entity), zone);
                    if let Some(record) = self.write(entity, verdict) {
                        answers.push_back(Answer::Loaded { entity, record });
                    }
                }
                answers.push_back(Answer::AllLoaded);
            }
        }
    }

    /// What it wrote, if it did. This store has one copy, so it is never behind.
    fn write(&mut self, entity: EntityId, verdict: Verdict) -> Option<Record> {
        let Verdict::Write(record) = verdict else {
            return None;
        };
        self.records.insert(entity, record.clone());
        Some(record)
    }
}
