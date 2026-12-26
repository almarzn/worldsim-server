//! The townspeople: what they notice, what they remember and what they want their body to do.

use std::sync::Arc;

use worldsim_core::ai::{Ai, Input, Memory, Run, Score, Status, TaskId, Tasks, Trace};
use worldsim_core::{
    Ability, Character, Driving, EntityState, Go, KindId, Order, Places, Ride, Sense, Signs,
    StanceId, Tick, Universe, Vec3,
};

use crate::{
    ARMED, CAR, CONFRONTING, FIRING, FLEEING, HURRYING, PEDESTRIAN, PLAYER, Person, Someone,
    Threat, USUAL, Urban, World, worst,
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
        let mut dice = Dice(seed);
        // Few are brave: about one in six is above what it takes to stand up to a weapon.
        let courage = dice.roll().powi(4);
        let health = FRAILEST + (1.0 - FRAILEST) * dice.roll();
        let memories = &self.world.memories;
        let retention = memories[usize::from(dice.next()) % memories.len()];
        let stroll = STROLL_SPEED + STROLL_SPREAD * dice.roll();
        Box::new(Townsperson {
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
        })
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

/// `SplitMix64`: the same seed rolls the same character on every machine.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u16 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let [high, low, ..] = (z ^ (z >> 31)).to_be_bytes();
        u16::from_be_bytes([high, low])
    }

    /// From 0 to 1.
    fn roll(&mut self) -> f32 {
        f32::from(self.next()) / f32::from(u16::MAX)
    }
}

struct Townsperson {
    world: Arc<World>,
    person: Person,
    /// What it was born with. The body's health lowers it.
    health: f32,
    /// Its own pace.
    stroll: f32,
    /// Where the screams came from when it began to hurry. It keeps to them, because each new one
    /// would turn it around, and in a panic they come from everywhere. Whoever saves a character
    /// saves these too, since a resumed task does not note them again.
    screams: Places,
    run: Run,
}

impl Character for Townsperson {
    fn kind(&self) -> KindId {
        PEDESTRIAN
    }

    fn notice(&mut self, now: Tick, own: &EntityState, other: &EntityState, sense: Sense) {
        let threatens = sense == Sense::Pain
            || other.stance == FIRING
            || (other.stance == ARMED && sense == Sense::Sight);
        let (memory, certainty) = if threatens {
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
    }

    fn think(&mut self, now: Tick, own: &EntityState) -> Order {
        self.person.memory.forget_faded(now);
        self.person.rumors.forget_faded(now);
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
        };
        let facts = self.world.facts(&self.person, now);
        let input = Input {
            now,
            facts: &facts,
            events: &[],
        };
        self.world.tree.step(&mut self.run, &input, &mut doing);
        doing.order
    }
}

const STAY: Order = Order {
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
}

impl Tasks for Doing<'_> {
    // The order is made again each time, so a task leaves nothing else behind.
    fn forget_all(&mut self) {}
    fn enter(&mut self, task: TaskId) {
        if task == self.world.tasks.hurry {
            *self.screams = self.rumors;
        }
    }
    fn resume(&mut self, _: TaskId) {}
    fn exit(&mut self, _: TaskId) {}

    fn tick(&mut self, task: TaskId) -> Status {
        let tasks = &self.world.tasks;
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
