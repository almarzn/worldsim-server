//! A tiny urban universe: its facts, its tasks and one small tree. No final behavior.

use std::cmp::Ordering;

use worldsim_core::Tick;
use worldsim_core::ai::{
    Condition, Consideration, Curve, FactId, Facts, Memory, Pick, Score, StateDef, Tree,
    TreeBuilder, TreeError, Utility, Vocabulary,
};

/// The name of each [`KindId`](worldsim_core::KindId), in order.
pub const KINDS: [&str; 3] = ["unknown", "player", "pedestrian"];

/// The name of each [`StanceId`](worldsim_core::StanceId), in order.
///
/// `armed` holds a weapon in plain sight. `fleeing` runs and screams, `hurrying` runs without a sound.
pub const STANCES: [&str; 5] = ["usual", "armed", "fleeing", "hurrying", "confronting"];

/// Whoever a person may remember.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Someone(pub u32);

/// What a person knew of a threat when it saw or heard of it.
///
/// Of two that are equally certain and as recent, the greater is kept: the more dangerous, then
/// the nearer.
#[derive(Clone, Copy, Debug)]
pub struct Threat {
    pub danger: Score,
    /// In metres.
    pub distance: f32,
}

impl Ord for Threat {
    fn cmp(&self, other: &Self) -> Ordering {
        self.danger
            .get()
            .total_cmp(&other.danger.get())
            .then_with(|| other.distance.total_cmp(&self.distance))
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
    /// Who has threatened this person.
    pub memory: Memory<Someone, Threat>,
    /// 0 to 1.
    pub courage: f32,
    /// 0 to 1.
    pub health: f32,
}

struct Ids {
    threat: FactId,
    threat_distance: FactId,
    courage: FactId,
    health: FactId,
}

pub struct Urban {
    names: Vocabulary,
    ids: Ids,
    tree: Tree,
}

struct Knows<'a> {
    ids: &'a Ids,
    person: &'a Person,
    threat: f32,
    threat_distance: f32,
}

impl Facts for Knows<'_> {
    fn number(&self, fact: FactId) -> f32 {
        let &Knows {
            ids,
            person,
            threat,
            threat_distance,
        } = self;
        if fact == ids.threat {
            threat
        } else if fact == ids.threat_distance {
            threat_distance
        } else if fact == ids.courage {
            person.courage
        } else if fact == ids.health {
            person.health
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
            courage: fact("courage")?,
            health: fact("health")?,
        };
        for task in ["stroll", "rest", "flee", "fight"] {
            names.tasks.declare(task)?;
        }
        let tree = TreeBuilder::new(&names, tree()).build()?;
        Ok(Self { names, ids, tree })
    }

    pub fn names(&self) -> &Vocabulary {
        &self.names
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    pub fn facts<'a>(&'a self, person: &'a Person, now: Tick) -> impl Facts + 'a {
        // The worst remembered threat: danger times certainty, then the nearest.
        let (threat, threat_distance) = person
            .memory
            .all(now)
            .map(|(trace, certainty)| {
                let Threat { danger, distance } = trace.known;
                (danger.get() * certainty.get(), distance)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then_with(|| b.1.total_cmp(&a.1)))
            .unwrap_or_default();
        Knows {
            ids: &self.ids,
            person,
            threat,
            threat_distance,
        }
    }
}

fn tree() -> StateDef {
    let leaf = |name| StateDef::leaf(name).task(name);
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
    .utility(Utility::<&str>::new(Score::new(0.5), Vec::new()));

    let threatened = StateDef::group(
        "threatened",
        best(0.1),
        [
            leaf("flee").utility(score(vec![
                by("courage", 1.25, 0.0),
                by("health", 1.5, 0.0),
                by("threat_distance", -100.0, 100.0),
            ])),
            leaf("fight").utility(score(vec![
                by("courage", 0.0, 1.0),
                by("health", 0.0, 1.0),
                by("threat_distance", 100.0, 0.0),
            ])),
        ],
    )
    .when(Condition::AtLeast("threat", 0.5));

    StateDef::group("root", best(0.0), [calm, threatened])
}
