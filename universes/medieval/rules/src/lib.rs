//! A tiny medieval universe, with horses and bows. No final behavior.

use worldsim_core::ai::{
    Condition, Consideration, Curve, FactId, Facts, Pick, Score, StateDef, Tree, TreeBuilder,
    Utility, Vocabulary,
};

/// One character's situation and character.
#[derive(Clone, Copy, Debug)]
pub struct Villager {
    /// 0 to 1.
    pub threat: f32,
    /// In metres.
    pub threat_distance: f32,
    /// 0 to 1.
    pub courage: f32,
    /// 0 to 1.
    pub health: f32,
    pub has_horse: bool,
    pub arrows: u16,
}

struct Ids {
    threat: FactId,
    threat_distance: FactId,
    courage: FactId,
    health: FactId,
    has_horse: FactId,
    arrows: FactId,
}

pub struct Medieval {
    names: Vocabulary,
    ids: Ids,
    tree: Tree,
}

struct Knows<'a> {
    ids: &'a Ids,
    villager: &'a Villager,
}

impl Facts for Knows<'_> {
    fn number(&self, fact: FactId) -> f32 {
        let Knows { ids, villager } = self;
        if fact == ids.threat {
            villager.threat
        } else if fact == ids.threat_distance {
            villager.threat_distance
        } else if fact == ids.courage {
            villager.courage
        } else if fact == ids.health {
            villager.health
        } else if fact == ids.has_horse {
            f32::from(u8::from(villager.has_horse))
        } else if fact == ids.arrows {
            f32::from(villager.arrows)
        } else {
            0.0
        }
    }
}

impl Default for Medieval {
    fn default() -> Self {
        Self::new()
    }
}

impl Medieval {
    pub fn new() -> Self {
        let mut names = Vocabulary::default();
        let mut fact = |name| names.facts.declare(name).expect("distinct facts");
        let ids = Ids {
            threat: fact("threat"),
            threat_distance: fact("threat_distance"),
            courage: fact("courage"),
            health: fact("health"),
            has_horse: fact("has_horse"),
            arrows: fact("arrows"),
        };
        for task in ["walk", "sit", "gallop_away", "loose_arrows"] {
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

    pub fn facts<'a>(&'a self, villager: &'a Villager) -> impl Facts + 'a {
        Knows {
            ids: &self.ids,
            villager,
        }
    }
}

fn tree() -> StateDef {
    let leaf = |name, task| StateDef::leaf(name).task(task);
    let best = |keep_bonus| Pick::Best {
        keep_bonus: Score::new(keep_bonus),
    };
    let by = |fact, from, to| Consideration::new(fact, from, to, Curve::Linear);
    let score = |considerations| Utility::new(Score::ONE, considerations);

    let calm = StateDef::group(
        "calm",
        best(0.1),
        [
            leaf("stroll", "walk").utility(score(vec![by("health", 0.0, 1.0)])),
            leaf("rest", "sit").utility(score(vec![by("health", 1.0, 0.0)])),
        ],
    )
    .utility(Utility::<&str>::new(Score::new(0.5), Vec::new()));

    let threatened = StateDef::group(
        "threatened",
        best(0.1),
        [
            leaf("flee", "gallop_away").utility(score(vec![
                by("courage", 1.25, 0.0),
                by("health", 1.5, 0.0),
                by("has_horse", -1.0, 1.0),
            ])),
            leaf("fight", "loose_arrows").utility(score(vec![
                by("courage", 0.0, 1.0),
                by("health", 0.0, 1.0),
                by("arrows", 0.0, 5.0),
                by("threat_distance", -20.0, 60.0),
            ])),
        ],
    )
    .when(Condition::AtLeast("threat", 0.5));

    StateDef::group("root", best(0.0), [calm, threatened])
}
