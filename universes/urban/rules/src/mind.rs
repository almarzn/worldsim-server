//! The townspeople: what they notice, what they remember and what they want their body to do.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use worldsim_core::ai::{Ai, Input, Memory, Run, Score, Status, TaskId, Tasks, Trace};
use worldsim_core::{
    Ability, Character, Driving, EntityId, EntityState, Go, KindId, LookId, Order, Places, Record,
    Ride, Sense, Sight, Signs, StanceId, TICKS_PER_SECOND, Tick, Universe, Vec3, Word,
};

use crate::officer::Officer;
use crate::saved;
use crate::{
    ARMED, BELIEVED, CALLING, CAR, CONFRONTING, ERRANDS, FIRING, FLEEING, HURRYING, OUTFITS,
    PEDESTRIAN, PLAYER, Person, Someone, TOPICS, Threat, USUAL, Urban, WEAPON_REPORTED, World,
    holds_weapon, worst,
};

/// Meters.
const WEAPON_SEEN_FROM: f32 = 40.0;
const SHOT_HEARD_FROM: f32 = 60.0;
const SCREAM_HEARD_FROM: f32 = 15.0;

const PISTOL_RANGE: f32 = 60.0;
/// Percent of a whole health.
const PISTOL_HARM: u8 = 34;
/// Ticks.
const PISTOL_COOLDOWN: u64 = 5;

/// Meters per second.
const STROLL_SPEED: f32 = 1.2;
/// How much more the fastest stroller does.
const STROLL_SPREAD: f32 = 0.4;
const FLEE_SPEED: f32 = 4.0;
const HURRY_SPEED: f32 = 3.0;
const CONFRONT_SPEED: f32 = 2.0;
/// Meters: how near the brave come to the threat.
const CONFRONT_NEAR: f32 = 2.0;

/// How sure one is of what a scream means. Little above what it takes to act, so that it soon passes.
const RUMOR_CERTAINTY: f32 = 0.6;
/// The health of the frailest, out of 1.
const FRAILEST: f32 = 0.4;

/// The share of people who are the kind to call.
const CALLERS: f32 = 0.4;
/// Ticks without a weapon in sight before one stops to call.
const QUIET: u64 = 2 * TICKS_PER_SECOND;
/// Ticks that a call takes.
const CALL: u64 = 3 * TICKS_PER_SECOND;
/// Ticks without a weapon in someone's hands after which the next one is worth another call: 20 s.
const NEW_OFFENCE: u64 = 20 * TICKS_PER_SECOND;
/// What one has to say and nobody has asked for. The oldest is dropped beyond.
const WORDS: usize = 8;

// Each draw that came after the first characters has dice of its own, so that the older draws give what they gave.
const OUTFIT_DICE: u64 = 0x6f75_7466_6974_0001;
const CALLER_DICE: u64 = 0x6361_6c6c_6572_0001;
const OFFICER_DICE: u64 = 0x6f66_6669_6365_0001;

impl Urban {
    fn officer(&self, seed: u64) -> Officer {
        Officer::new(Arc::clone(&self.force), seed)
    }

    fn townsperson(&self, seed: u64) -> Townsperson {
        let mut dice = Dice(seed);
        // Few are brave: about one in six is above what it takes to stand up to a weapon.
        let courage = dice.roll().powi(4);
        let health = FRAILEST + (1.0 - FRAILEST) * dice.roll();
        let memories = &self.world.memories;
        let retention = memories[usize::from(dice.next()) % memories.len()];
        let stroll = STROLL_SPEED + STROLL_SPREAD * dice.roll();
        Townsperson {
            world: Arc::clone(&self.world),
            person: Person {
                memory: Memory::new(retention),
                rumors: Memory::new(retention),
                courage,
                health,
            },
            health,
            stroll,
            screams: Places::default(),
            run: Run::default(),
            witness: Witness {
                caller: Dice(seed ^ CALLER_DICE).roll() < CALLERS,
                seen: BTreeMap::new(),
                last_weapon: None,
                calling_since: None,
            },
            confronting: false,
            words: Words::default(),
        }
    }
}

impl Universe for Urban {
    fn player(&self) -> KindId {
        PLAYER
    }

    fn player_stance(&self, wished: StanceId) -> StanceId {
        if wished == ARMED { ARMED } else { USUAL }
    }

    fn ability(&self, own: &EntityState) -> Option<Ability> {
        (own.stance == ARMED && own.aboard.is_none()).then_some(Ability {
            range: PISTOL_RANGE,
            harm: PISTOL_HARM,
            cooldown: PISTOL_COOLDOWN,
            stance: FIRING,
        })
    }

    fn character(&self, seed: u64) -> Box<dyn Character> {
        if Dice(seed ^ OFFICER_DICE).next() % 100 < u16::from(self.officers) {
            Box::new(self.officer(seed))
        } else {
            Box::new(self.townsperson(seed))
        }
    }

    // The record says what it is, whatever the share of officers is by now.
    fn resume(&self, seed: u64, saved: &Record) -> Box<dyn Character> {
        if let Some(lived) = saved.get(saved::OFFICER).flatten()
            && let Some(officer) = self.officer(seed).recall(&lived)
        {
            return Box::new(officer);
        }
        if let Some(lived) = saved.get(saved::TOWNSPERSON).flatten()
            && let Some(person) = self.townsperson(seed).recall(&lived)
        {
            return Box::new(person);
        }
        self.character(seed)
    }

    fn look(&self, state: &EntityState) -> LookId {
        look_of(state)
    }

    fn topics(&self) -> &[&'static str] {
        &TOPICS
    }

    fn errands(&self) -> &[&'static str] {
        &ERRANDS
    }

    fn ride(&self, seed: u64) -> Option<Ride> {
        let mut dice = Dice(seed);
        let mut between = |low: f32, high: f32| low + (high - low) * dice.roll();
        Some(Ride {
            kind: CAR,
            // One kind, one size: whoever draws it only knows the kind.
            length: 4.3,
            width: 1.8,
            height: 1.5,
            top_speed: between(30.0, 42.0),
            gains: between(1.5, 2.5),
            brakes: between(2.5, 3.5),
            most_gains: 7.0,
            driving: Driving {
                boards_from: 3.0,
                boards_below: 1.0,
                leaves_below: 3.0,
                harms_from: 3.0,
                kills_from: 15.0,
            },
        })
    }

    fn signs(&self, state: &EntityState) -> Signs {
        let mut signs = Signs::default();
        // Whoever is down draws no attention.
        if state.health.percent() == 0 {
            return signs;
        }
        if state.stance == ARMED {
            signs.seen = WEAPON_SEEN_FROM;
        } else if state.stance == FIRING {
            signs.seen = WEAPON_SEEN_FROM;
            signs.heard = SHOT_HEARD_FROM;
        } else if state.stance == FLEEING {
            signs.heard = SCREAM_HEARD_FROM;
        }
        signs
    }
}

/// The outfit of a player or a pedestrian, the same for ever. Nothing else has a look.
pub(crate) fn look_of(state: &EntityState) -> LookId {
    if state.kind != PLAYER && state.kind != PEDESTRIAN {
        return LookId::default();
    }
    let EntityId(id) = state.id;
    #[expect(clippy::cast_possible_truncation, reason = "the outfits are a few")]
    let outfits = OUTFITS.len() as u16 - 1;
    LookId(1 + Dice(id ^ OUTFIT_DICE).next() % outfits)
}

/// How `other` is at this tick, without saying who it is.
pub(crate) fn sight_of(other: &EntityState, now: Tick) -> Sight {
    Sight {
        kind: other.kind,
        stance: other.stance,
        look: look_of(other),
        place: other.position,
        heading: other.heading,
        at: now,
    }
}

/// What a character has to say, in order.
#[derive(Default)]
pub(crate) struct Words(VecDeque<Word>);

impl Words {
    pub(crate) fn say(&mut self, word: Word) {
        if self.0.len() == WORDS {
            self.0.pop_front();
        }
        self.0.push_back(word);
    }

    pub(crate) fn next(&mut self) -> Option<Word> {
        self.0.pop_front()
    }
}

/// `SplitMix64`: the same seed rolls the same character on every machine.
pub(crate) struct Dice(pub(crate) u64);

impl Dice {
    pub(crate) fn next(&mut self) -> u16 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let [high, low, ..] = (z ^ (z >> 31)).to_be_bytes();
        u16::from_be_bytes([high, low])
    }

    /// From 0 to 1.
    pub(crate) fn roll(&mut self) -> f32 {
        f32::from(self.next()) / f32::from(u16::MAX)
    }
}

pub(crate) struct Townsperson {
    pub(crate) world: Arc<World>,
    pub(crate) person: Person,
    /// What it was born with. The body's health lowers it.
    health: f32,
    /// Its own pace.
    stroll: f32,
    /// Where the screams came from when it began to hurry. It keeps to them, because each new one
    /// would turn it around, and in a panic they come from everywhere. A resumed task does
    /// not note them again, so they are saved.
    pub(crate) screams: Places,
    pub(crate) run: Run,
    pub(crate) witness: Witness,
    /// Its last order stood up to a weapon.
    pub(crate) confronting: bool,
    words: Words,
}

/// What it takes to report the weapons that one has seen.
pub(crate) struct Witness {
    /// The kind to call.
    caller: bool,
    /// Each one that it remembers with a weapon. Freed with the memory, so it holds no more.
    pub(crate) seen: BTreeMap<Someone, Seen>,
    /// When it last saw any weapon.
    pub(crate) last_weapon: Option<Tick>,
    pub(crate) calling_since: Option<Tick>,
}

pub(crate) struct Seen {
    pub(crate) sight: Sight,
    pub(crate) reported: bool,
}

impl Witness {
    /// Drops what the memory has let go of.
    fn forget(&mut self, memory: &Memory<Someone, Threat>, now: Tick) {
        self.seen
            .retain(|&subject, _| memory.recall(subject, now).is_some());
    }

    /// How many it is ready to report.
    fn to_report(&self, now: Tick) -> usize {
        let quiet = self
            .last_weapon
            .is_some_and(|at| now.0.saturating_sub(at.0) >= QUIET);
        if !(self.caller && quiet) {
            return 0;
        }
        self.seen.values().filter(|seen| !seen.reported).count()
    }
}

impl Character for Townsperson {
    fn kind(&self) -> KindId {
        PEDESTRIAN
    }

    fn save(&self, now: Tick) -> Record {
        self.remember(now)
    }

    fn notice(&mut self, now: Tick, own: &EntityState, other: &EntityState, sense: Sense) {
        let threatens = sense == Sense::Pain
            || other.stance == FIRING
            || (other.stance == ARMED && sense == Sense::Sight);
        let (memory, certainty) = if threatens {
            // Forgotten and seen again is new.
            self.witness.forget(&self.person.memory, now);
            (&mut self.person.memory, Score::ONE)
        } else if other.stance == FLEEING {
            (&mut self.person.rumors, Score::new(RUMOR_CERTAINTY))
        } else {
            return;
        };
        let (from, place) = (own.position, other.position);
        memory.learn(Trace {
            subject: Someone(other.id),
            known: Threat {
                danger: Score::ONE,
                distance: (place.x - from.x)
                    .hypot(place.y - from.y)
                    .hypot(place.z - from.z),
                place,
            },
            at: now,
            certainty,
        });
        if threatens {
            self.witness.last_weapon = Some(now);
        }
        // One who only hears a shot, or feels it, cannot say what the other looks like.
        if holds_weapon(other.stance) && sense == Sense::Sight {
            let sight = sight_of(other, now);
            self.witness
                .seen
                .entry(Someone(other.id))
                .and_modify(|seen| {
                    seen.reported &= now.0.saturating_sub(seen.sight.at.0) < NEW_OFFENCE;
                    seen.sight = sight;
                })
                .or_insert(Seen {
                    sight,
                    reported: false,
                });
            self.witness.forget(&self.person.memory, now);
        }
    }

    fn think(&mut self, now: Tick, own: &EntityState) -> Order {
        self.person.memory.forget_faded(now);
        self.person.rumors.forget_faded(now);
        self.witness.forget(&self.person.memory, now);
        self.person.health = self.health * f32::from(own.health.percent()) / 100.0;
        let places = |memory: &Memory<Someone, Threat>| {
            memory
                .all(now)
                .map(|(trace, _)| trace.known.place)
                .collect()
        };
        let mut doing = Doing {
            world: &self.world,
            threat: worst(&self.person.memory, now).map(|(_, threat)| threat.place),
            threats: places(&self.person.memory),
            rumors: places(&self.person.rumors),
            screams: &mut self.screams,
            stroll: self.stroll,
            order: STAY,
            now,
            witness: &mut self.witness,
            words: &mut self.words,
        };
        #[expect(clippy::cast_precision_loss, reason = "a memory holds a few")]
        let to_report = doing.witness.to_report(now) as f32;
        let mut facts = self.world.facts(&self.person, now);
        // Nobody stops to call while others scream around.
        facts.to_report = if facts.alarm < BELIEVED {
            to_report
        } else {
            0.0
        };
        facts.confronting = f32::from(u8::from(self.confronting));
        let input = Input {
            now,
            facts: &facts,
            events: &[],
        };
        self.world.tree.step(&mut self.run, &input, &mut doing);
        self.confronting = doing.order.stance == CONFRONTING;
        doing.order
    }

    fn tell(&mut self) -> Option<Word> {
        self.words.next()
    }
}

pub(crate) const STAY: Order = Order {
    go: Go::Stay,
    speed: 0.0,
    stance: USUAL,
    wary: false,
};

/// The order that the active task gives this time.
struct Doing<'a> {
    world: &'a World,
    /// The worst one.
    threat: Option<Vec3>,
    threats: Places,
    rumors: Places,
    screams: &'a mut Places,
    stroll: f32,
    order: Order,
    now: Tick,
    witness: &'a mut Witness,
    words: &'a mut Words,
}

impl Doing<'_> {
    /// Says what it saw once the call is over.
    fn call(&mut self) -> Status {
        self.order = Order {
            stance: CALLING,
            wary: true,
            ..STAY
        };
        let since = *self.witness.calling_since.get_or_insert(self.now);
        if self.now.0.saturating_sub(since.0) < CALL {
            return Status::Running;
        }
        for seen in self.witness.seen.values_mut() {
            if !seen.reported {
                seen.reported = true;
                self.words.say(Word::News {
                    topic: WEAPON_REPORTED,
                    sight: Some(seen.sight),
                });
            }
        }
        Status::Done
    }
}

impl Tasks for Doing<'_> {
    // The order is made again each time. Only a call takes time to make, and only screams are kept.
    fn forget_all(&mut self) {
        self.witness.calling_since = None;
    }

    fn enter(&mut self, task: TaskId) {
        if task == self.world.tasks.call {
            self.witness.calling_since = Some(self.now);
        } else if task == self.world.tasks.hurry {
            *self.screams = self.rumors;
        }
    }

    fn resume(&mut self, _: TaskId) {}

    fn exit(&mut self, task: TaskId) {
        if task == self.world.tasks.call {
            self.witness.calling_since = None;
        }
    }

    fn tick(&mut self, task: TaskId) -> Status {
        let tasks = &self.world.tasks;
        if task == tasks.call {
            return self.call();
        }
        let away = |from, speed, stance| {
            Some(Order {
                go: Go::AwayFrom(from),
                speed,
                stance,
                wary: true,
            })
        };
        let order = if task == tasks.stroll {
            Some(Order {
                go: Go::Wander,
                speed: self.stroll,
                stance: USUAL,
                wary: false,
            })
        } else if task == tasks.rest {
            Some(STAY)
        } else if task == tasks.flee {
            away(self.threats, FLEE_SPEED, FLEEING)
        } else if task == tasks.hurry {
            away(*self.screams, HURRY_SPEED, HURRYING)
        } else if task == tasks.fight {
            self.threat.map(|goal| Order {
                go: Go::To {
                    goal,
                    near: CONFRONT_NEAR,
                },
                speed: CONFRONT_SPEED,
                stance: CONFRONTING,
                wary: true,
            })
        } else {
            None
        };
        self.order = order.unwrap_or(STAY);
        Status::Running
    }
}
