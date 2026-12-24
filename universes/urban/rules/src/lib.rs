//! A tiny urban universe: its facts, its tasks and one small tree. No final behavior.

use worldsim_core::ai::{
    Condition, Consideration, Curve, FactId, Facts, Pick, Score, StateDef, Tree, TreeBuilder,
    Utility, Vocabulary,
};

/// One character's situation and character.
#[derive(Clone, Copy, Debug)]
pub struct Person {
    /// 0 to 1.
    pub threat: f32,
    /// In metres.
    pub threat_distance: f32,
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
}

impl Facts for Knows<'_> {
    fn number(&self, fact: FactId) -> f32 {
        let Knows { ids, person } = self;
        if fact == ids.threat {
            person.threat
        } else if fact == ids.threat_distance {
            person.threat_distance
        } else if fact == ids.courage {
            person.courage
        } else if fact == ids.health {
            person.health
        } else {
            0.0
        }
    }
}

impl Default for Urban {
    fn default() -> Self {
        Self::new()
    }
}

impl Urban {
    pub fn new() -> Self {
        let mut names = Vocabulary::default();
        let mut fact = |name| names.facts.declare(name).expect("distinct facts");
        let ids = Ids {
            threat: fact("threat"),
            threat_distance: fact("threat_distance"),
            courage: fact("courage"),
            health: fact("health"),
        };
        for task in ["stroll", "rest", "flee", "fight"] {
            names.tasks.declare(task).expect("distinct tasks");
        }
        let tree = TreeBuilder::new(&names, tree())
            .build()
            .expect("valid tree");
        Self { names, ids, tree }
    }

    pub fn names(&self) -> &Vocabulary {
        &self.names
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    pub fn facts<'a>(&'a self, person: &'a Person) -> impl Facts + 'a {
        Knows {
            ids: &self.ids,
            person,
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
