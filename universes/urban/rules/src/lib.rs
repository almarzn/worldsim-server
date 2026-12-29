//! A tiny urban universe: its facts, its tasks, one small tree and the townspeople who live by it. No final behavior.

mod mind;
mod officer;
mod saved;

use std::cmp::Ordering;
use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::Arc;

use worldsim_core::ai::{
    Condition, Consideration, Curve, FactId, Facts, Memory, Pick, Retention, Score, StateDef,
    TaskId, Tree, TreeBuilder, TreeError, Utility, Vocabulary,
};
use worldsim_core::{
    EntityId, ErrandKind, KindId, StanceId, TICKS_PER_SECOND, Tick, TopicId, Vec3,
};

/// The name of each [`KindId`](worldsim_core::KindId), in order.
pub const KINDS: [&str; 5] = ["unknown", "player", "pedestrian", "car", "officer"];

/// The name of each [`StanceId`](worldsim_core::StanceId), in order.
///
/// `armed` holds a weapon in plain sight, and `firing` has just fired it. `fleeing` runs and screams, `hurrying` runs
/// without a sound. `calling` tells of a weapon. `searching` and `pursuing` are an officer after someone.
pub const STANCES: [&str; 9] = [
    "usual",
    "armed",
    "fleeing",
    "hurrying",
    "confronting",
    "firing",
    "calling",
    "searching",
    "pursuing",
];

/// The name of each [`LookId`](worldsim_core::LookId), in order: what a player or a pedestrian wears.
pub const OUTFITS: [&str; 13] = [
    "unknown",
    "red_jacket",
    "blue_jacket",
    "green_jacket",
    "black_hoodie",
    "grey_hoodie",
    "white_shirt",
    "yellow_raincoat",
    "brown_coat",
    "orange_vest",
    "purple_sweater",
    "denim_jacket",
    "striped_shirt",
];

/// The name of each [`TopicId`](worldsim_core::TopicId), in order.
pub const TOPICS: [&str; 6] = [
    "on_patrol",
    "weapon_reported",
    "weapon_seen",
    "suspect_seen",
    "suspect_caught",
    "officer_hurt",
];

/// The name of each [`ErrandKind`](worldsim_core::ErrandKind), in order.
pub const ERRANDS: [&str; 1] = ["search"];

const PLAYER: KindId = KindId(number(&KINDS, "player"));
const PEDESTRIAN: KindId = KindId(number(&KINDS, "pedestrian"));
const CAR: KindId = KindId(number(&KINDS, "car"));

const USUAL: StanceId = StanceId(number(&STANCES, "usual"));
const ARMED: StanceId = StanceId(number(&STANCES, "armed"));
const FLEEING: StanceId = StanceId(number(&STANCES, "fleeing"));
const HURRYING: StanceId = StanceId(number(&STANCES, "hurrying"));
const CONFRONTING: StanceId = StanceId(number(&STANCES, "confronting"));
const FIRING: StanceId = StanceId(number(&STANCES, "firing"));
const CALLING: StanceId = StanceId(number(&STANCES, "calling"));
const SEARCHING: StanceId = StanceId(number(&STANCES, "searching"));
const PURSUING: StanceId = StanceId(number(&STANCES, "pursuing"));
const OFFICER: KindId = KindId(number(&KINDS, "officer"));

const ON_PATROL: TopicId = TopicId(number(&TOPICS, "on_patrol"));
const WEAPON_REPORTED: TopicId = TopicId(number(&TOPICS, "weapon_reported"));
const WEAPON_SEEN: TopicId = TopicId(number(&TOPICS, "weapon_seen"));
const SUSPECT_SEEN: TopicId = TopicId(number(&TOPICS, "suspect_seen"));
const SUSPECT_CAUGHT: TopicId = TopicId(number(&TOPICS, "suspect_caught"));
const OFFICER_HURT: TopicId = TopicId(number(&TOPICS, "officer_hurt"));
const SEARCH: ErrandKind = ErrandKind(number(&ERRANDS, "search"));

/// Whether whoever stands like this has a weapon in hand.
fn holds_weapon(stance: StanceId) -> bool {
    stance == ARMED || stance == FIRING
}

/// Where `wanted` is in `names`. Only for constants: a name that is not there then stops the build.
const fn number(names: &[&str], wanted: &str) -> u16 {
    let wanted = wanted.as_bytes();
    let mut number = 0;
    loop {
        let name = names[number as usize].as_bytes();
        let mut same = 0;
        while same < name.len() && same < wanted.len() && name[same] == wanted[same] {
            same += 1;
        }
        if same == name.len() && same == wanted.len() {
            return number;
        }
        number += 1;
    }
}

/// How much a person must believe in a threat or in a rumor to act on it.
const BELIEVED: f32 = 0.5;
/// Only those this brave stand up to a weapon.
const BRAVE: f32 = 0.5;
/// How fast one person or another forgets: 5 to 20 seconds, in ticks.
const HALF_LIVES: [NonZeroU32; 6] = [
    ticks(5),
    ticks(8),
    ticks(11),
    ticks(14),
    ticks(17),
    ticks(20),
];
const FORGET_BELOW: f32 = 0.1;
/// How many others one person keeps track of.
const CAPACITY: NonZeroUsize = NonZeroUsize::MIN.saturating_add(3);

#[expect(
    clippy::cast_possible_truncation,
    reason = "the ticks of a second are a few"
)]
const fn ticks(seconds: u32) -> NonZeroU32 {
    NonZeroU32::MIN.saturating_add(seconds * TICKS_PER_SECOND as u32 - 1)
}

/// Whoever a person may remember.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Someone(pub EntityId);

/// What a person knew of a threat when it saw or heard of it.
///
/// Of two that are equally certain and as recent, the greater is kept: the more dangerous, then
/// the nearer. The place only settles what is left, so that the order of arrival changes nothing.
#[derive(Clone, Copy, Debug)]
pub struct Threat {
    pub danger: Score,
    /// In metres.
    pub distance: f32,
    /// Where the threat was.
    pub place: Vec3,
}

impl Ord for Threat {
    fn cmp(&self, other: &Self) -> Ordering {
        self.danger
            .get()
            .total_cmp(&other.danger.get())
            .then_with(|| other.distance.total_cmp(&self.distance))
            .then_with(|| self.place.x.total_cmp(&other.place.x))
            .then_with(|| self.place.y.total_cmp(&other.place.y))
            .then_with(|| self.place.z.total_cmp(&other.place.z))
    }
}

impl PartialOrd for Threat {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Threat {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Threat {}

/// One character's situation and character.
#[derive(Clone, Debug)]
pub struct Person {
    /// Who has threatened this person, as it saw them.
    pub memory: Memory<Someone, Threat>,
    /// Who it has heard scream. Kept apart, so that a rumor never replaces what it saw.
    pub rumors: Memory<Someone, Threat>,
    /// 0 to 1.
    pub courage: f32,
    /// 0 to 1.
    pub health: f32,
}

struct Ids {
    threat: FactId,
    threat_distance: FactId,
    alarm: FactId,
    courage: FactId,
    health: FactId,
    to_report: FactId,
    confronting: FactId,
}

struct Tasked {
    stroll: TaskId,
    rest: TaskId,
    flee: TaskId,
    hurry: TaskId,
    fight: TaskId,
    call: TaskId,
}

pub struct Urban {
    world: Arc<World>,
    force: Arc<officer::Force>,
    /// About how many of a hundred characters are officers.
    officers: u8,
}

/// What the universe shares with each of its characters.
struct World {
    names: Vocabulary,
    ids: Ids,
    tasks: Tasked,
    tree: Tree,
    memories: Vec<Retention>,
}

struct Knows<'a> {
    ids: &'a Ids,
    person: &'a Person,
    threat: f32,
    threat_distance: f32,
    alarm: f32,
    /// How many subjects it has seen with a weapon and is ready to report.
    to_report: f32,
    /// 1 while it stands up to a weapon.
    confronting: f32,
}

impl Facts for Knows<'_> {
    fn number(&self, fact: FactId) -> f32 {
        let &Knows {
            ids,
            person,
            threat,
            threat_distance,
            alarm,
            to_report,
            confronting,
        } = self;
        if fact == ids.threat {
            threat
        } else if fact == ids.threat_distance {
            threat_distance
        } else if fact == ids.alarm {
            alarm
        } else if fact == ids.courage {
            person.courage
        } else if fact == ids.health {
            person.health
        } else if fact == ids.to_report {
            to_report
        } else if fact == ids.confronting {
            confronting
        } else {
            0.0
        }
    }
}

impl Urban {
    pub fn new() -> Result<Self, TreeError> {
        let mut names = Vocabulary::default();
        let mut fact = |name| names.facts.declare(name);
        let ids = Ids {
            threat: fact("threat")?,
            threat_distance: fact("threat_distance")?,
            alarm: fact("alarm")?,
            courage: fact("courage")?,
            health: fact("health")?,
            to_report: fact("to_report")?,
            confronting: fact("confronting")?,
        };
        let mut task = |name| names.tasks.declare(name);
        let tasks = Tasked {
            stroll: task("stroll")?,
            rest: task("rest")?,
            flee: task("flee")?,
            hurry: task("hurry")?,
            fight: task("fight")?,
            call: task("call")?,
        };
        let tree = TreeBuilder::new(&names, tree()).build()?;
        let memories = HALF_LIVES
            .iter()
            .map(|&half_life| {
                Retention::new(half_life, Score::new(FORGET_BELOW), CAPACITY).map_err(|_| {
                    TreeError::BadNumber {
                        state: "memory".to_owned(),
                        fact: "half_life".to_owned(),
                    }
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            world: Arc::new(World {
                names,
                ids,
                tasks,
                tree,
                memories,
            }),
            force: Arc::new(officer::Force::new()?),
            officers: 0,
        })
    }

    /// Makes about `percent` of the characters officers. The others are those that the same seeds gave before.
    #[must_use]
    pub fn patrolled(mut self, percent: u8) -> Self {
        self.officers = percent;
        self
    }

    pub fn names(&self) -> &Vocabulary {
        &self.world.names
    }

    pub fn tree(&self) -> &Tree {
        &self.world.tree
    }

    pub fn facts<'a>(&'a self, person: &'a Person, now: Tick) -> impl Facts + 'a {
        self.world.facts(person, now)
    }
}

impl World {
    fn facts<'a>(&'a self, person: &'a Person, now: Tick) -> Knows<'a> {
        let (threat, threat_distance) = worst(&person.memory, now)
            .map_or((0.0, 0.0), |(level, threat)| (level, threat.distance));
        let alarm = worst(&person.rumors, now).map_or(0.0, |(level, _)| level);
        Knows {
            ids: &self.ids,
            person,
            threat,
            threat_distance,
            alarm,
            // Only the character knows these.
            to_report: 0.0,
            confronting: 0.0,
        }
    }
}

/// The worst threat still remembered: danger times certainty, then the nearest.
fn worst(memory: &Memory<Someone, Threat>, now: Tick) -> Option<(f32, Threat)> {
    memory
        .all(now)
        .map(|(trace, certainty)| (trace.known.danger.get() * certainty.get(), trace.known))
        .max_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| b.1.distance.total_cmp(&a.1.distance))
        })
}

fn tree() -> StateDef {
    let leaf = |name| StateDef::leaf(name).task(name);
    let weight = |weight| Utility::<&str>::new(Score::new(weight), Vec::new());
    let best = |keep_bonus| Pick::Best {
        keep_bonus: Score::new(keep_bonus),
    };
    let by = |fact, from, to| Consideration::new(fact, from, to, Curve::Linear);
    let score = |considerations| Utility::new(Score::ONE, considerations);

    let calm = StateDef::group(
        "calm",
        best(0.1),
        [
            leaf("stroll").utility(score(vec![by("health", 0.0, 1.0)])),
            leaf("rest").utility(score(vec![by("health", 1.0, 0.0)])),
        ],
    )
    .utility(weight(0.5));

    // Below a threat that was seen, above the calm.
    let alarmed = leaf("hurry")
        .utility(weight(0.8))
        .when(Condition::AtLeast("alarm", BELIEVED));

    let threatened = StateDef::group(
        "threatened",
        best(0.1),
        [
            leaf("flee").utility(score(vec![
                by("courage", 1.25, 0.0),
                by("health", 1.5, 0.0),
                by("threat_distance", -100.0, 100.0),
            ])),
            leaf("fight")
                .utility(score(vec![
                    by("courage", 0.0, 1.0),
                    by("health", 0.0, 1.0),
                    by("threat_distance", 100.0, 0.0),
                ]))
                .when(Condition::AtLeast("courage", BRAVE)),
        ],
    )
    .when(Condition::AtLeast("threat", BELIEVED));

    // Whoever has something to report stops, even on the run. Not while it stands up to the threat.
    let ripe = || Condition::AtLeast("to_report", 1.0);
    let report = leaf("call")
        .when(ripe())
        .when(Condition::AtMost("confronting", 0.0));

    StateDef::group("root", best(0.0), [calm, alarmed, threatened, report])
        .on_when([ripe()], "call")
}
