//! The people of the village: whoever sees a drawn blade flees it, and a guard stands up to it.

use std::cmp::Ordering;
use std::sync::Arc;

use worldsim_core::ai::{Ai, Input, Memory, Run, Score, Status, TaskId, Tasks, Trace};
use worldsim_core::{
    Ability, Character, Driving, EntityId, EntityState, Go, KindId, Order, Places, Record, Ride,
    Sense, Signs, StanceId, Tick, Universe, Vec3,
};

use crate::{
    BLADE_DRAWN, CART, CONFRONTING, FLEEING, GUARD, Knows, Medieval, PLAYER, STRIKING, USUAL,
    VILLAGER, Villager, World,
};

/// Meters.
const BLADE_SEEN_FROM: f32 = 30.0;
/// Meters: how near a guard comes with its bow.
const BOW_RANGE: f32 = 15.0;

const SWORD_REACH: f32 = 2.0;
/// Percent of a whole health.
const SWORD_HARM: u8 = 40;
/// Ticks.
const SWORD_COOLDOWN: u64 = 12;

/// Meters per second.
const WALK_SPEED: f32 = 1.3;
const RUN_SPEED: f32 = 4.0;
const GALLOP_SPEED: f32 = 7.0;
const ADVANCE_SPEED: f32 = 2.0;

const QUIVER: u16 = 12;

/// Where a drawn blade was. Of two that are as sure and as recent, the nearer is kept.
#[derive(Clone, Copy)]
pub(crate) struct Blade {
    pub(crate) distance: f32,
    pub(crate) place: Vec3,
}

impl Ord for Blade {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .distance
            .total_cmp(&self.distance)
            .then_with(|| self.place.x.total_cmp(&other.place.x))
            .then_with(|| self.place.y.total_cmp(&other.place.y))
            .then_with(|| self.place.z.total_cmp(&other.place.z))
    }
}

impl PartialOrd for Blade {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Blade {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Blade {}

impl Medieval {
    fn born(&self, seed: u64) -> Inhabitant {
        let mut dice = Dice(seed);
        // One in ten keeps watch.
        let guard = dice.roll() < 0.1;
        let courage = dice.roll();
        Inhabitant {
            world: Arc::clone(&self.world),
            kind: if guard { GUARD } else { VILLAGER },
            villager: Villager {
                threat: 0.0,
                threat_distance: 0.0,
                courage: if guard { 0.6 + 0.4 * courage } else { courage },
                health: 1.0,
                has_horse: !guard && dice.roll() < 0.2,
                arrows: if guard { QUIVER } else { 0 },
            },
            blades: Memory::new(self.world.memory),
            run: Run::default(),
        }
    }
}

impl Universe for Medieval {
    fn player(&self) -> KindId {
        PLAYER
    }

    fn player_stance(&self, wished: StanceId) -> StanceId {
        if wished == BLADE_DRAWN {
            BLADE_DRAWN
        } else {
            USUAL
        }
    }

    fn ability(&self, own: &EntityState) -> Option<Ability> {
        (own.stance == BLADE_DRAWN && own.aboard.is_none()).then_some(Ability {
            range: SWORD_REACH,
            harm: SWORD_HARM,
            cooldown: SWORD_COOLDOWN,
            stance: STRIKING,
        })
    }

    fn character(&self, seed: u64) -> Box<dyn Character> {
        Box::new(self.born(seed))
    }

    fn resume(&self, seed: u64, saved: &Record) -> Box<dyn Character> {
        Box::new(
            self.born(seed)
                .recall(saved)
                .unwrap_or_else(|| self.born(seed)),
        )
    }

    fn ride(&self, seed: u64) -> Option<Ride> {
        let mut dice = Dice(seed);
        // Carts are all built alike. Some horses are quicker.
        Some(Ride {
            kind: CART,
            length: 3.5,
            width: 1.6,
            height: 1.5,
            top_speed: 2.0 + dice.roll(),
            gains: 0.6,
            brakes: 1.2,
            most_gains: 1.5,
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
        if state.stance == BLADE_DRAWN || state.stance == STRIKING {
            signs.seen = BLADE_SEEN_FROM;
        }
        signs
    }
}

/// `SplitMix64`: the same seed rolls the same character on every machine.
struct Dice(u64);

impl Dice {
    /// From 0 to 1.
    fn roll(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let [high, low, ..] = (z ^ (z >> 31)).to_be_bytes();
        f32::from(u16::from_be_bytes([high, low])) / f32::from(u16::MAX)
    }
}

pub(crate) struct Inhabitant {
    pub(crate) world: Arc<World>,
    kind: KindId,
    villager: Villager,
    pub(crate) blades: Memory<EntityId, Blade>,
    pub(crate) run: Run,
}

impl Character for Inhabitant {
    fn kind(&self) -> KindId {
        self.kind
    }

    fn save(&self, now: Tick) -> Record {
        self.remember(now)
    }

    fn notice(&mut self, now: Tick, own: &EntityState, other: &EntityState, sense: Sense) {
        let drawn = other.stance == BLADE_DRAWN || other.stance == STRIKING;
        if sense != Sense::Pain && !(drawn && sense == Sense::Sight) {
            return;
        }
        let (from, place) = (own.position, other.position);
        self.blades.learn(Trace {
            subject: other.id,
            known: Blade {
                distance: (place.x - from.x)
                    .hypot(place.y - from.y)
                    .hypot(place.z - from.z),
                place,
            },
            at: now,
            certainty: Score::ONE,
        });
    }

    fn think(&mut self, now: Tick, own: &EntityState) -> Order {
        self.blades.forget_faded(now);
        // The surest, then the nearest.
        let worst = self
            .blades
            .all(now)
            .map(|(trace, certainty)| (certainty.get(), trace.known))
            .max_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        self.villager.threat = worst.map_or(0.0, |(certainty, _)| certainty);
        self.villager.threat_distance = worst.map_or(0.0, |(_, blade)| blade.distance);
        self.villager.health = f32::from(own.health.percent()) / 100.0;

        let mut doing = Doing {
            world: &self.world,
            blade: worst.map(|(_, blade)| blade.place),
            blades: self
                .blades
                .all(now)
                .map(|(trace, _)| trace.known.place)
                .collect(),
            horse: self.villager.has_horse,
            order: STAY,
        };
        let facts = Knows {
            ids: &self.world.ids,
            villager: &self.villager,
        };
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
    blade: Option<Vec3>,
    blades: Places,
    horse: bool,
    order: Order,
}

impl Tasks for Doing<'_> {
    // The order is made again each time, so a task leaves nothing behind.
    fn forget_all(&mut self) {}
    fn enter(&mut self, _: TaskId) {}
    fn resume(&mut self, _: TaskId) {}
    fn exit(&mut self, _: TaskId) {}

    fn tick(&mut self, task: TaskId) -> Status {
        let tasks = &self.world.tasks;
        let order = if task == tasks.walk {
            Some(Order {
                go: Go::Wander,
                speed: WALK_SPEED,
                stance: USUAL,
                wary: false,
            })
        } else if task == tasks.sit {
            Some(STAY)
        } else if task == tasks.gallop_away {
            Some(Order {
                go: Go::AwayFrom(self.blades),
                speed: if self.horse { GALLOP_SPEED } else { RUN_SPEED },
                stance: FLEEING,
                wary: true,
            })
        } else if task == tasks.loose_arrows {
            // No arrow flies yet: the damage comes later.
            self.blade.map(|goal| Order {
                go: Go::To {
                    goal,
                    near: BOW_RANGE,
                },
                speed: ADVANCE_SPEED,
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
