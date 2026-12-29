//! A tiny medieval universe, with horses and bows. No final behavior.

mod mind;
mod saved;

use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::Arc;

use worldsim_core::ai::{
    Condition, Consideration, Curve, FactId, Facts, Pick, Retention, Score, StateDef, TaskId, Tree,
    TreeBuilder, TreeError, Utility, Vocabulary,
};
use worldsim_core::{KindId, StanceId, TICKS_PER_SECOND};

/// The name of each [`KindId`], in order.
pub const KINDS: [&str; 5] = ["unknown", "player", "villager", "guard", "cart"];

/// The name of each [`StanceId`], in order.
pub const STANCES: [&str; 5] = ["usual", "blade_drawn", "fleeing", "confronting", "striking"];

const PLAYER: KindId = KindId(number(&KINDS, "player"));
const VILLAGER: KindId = KindId(number(&KINDS, "villager"));
const GUARD: KindId = KindId(number(&KINDS, "guard"));
const CART: KindId = KindId(number(&KINDS, "cart"));

const USUAL: StanceId = StanceId(number(&STANCES, "usual"));
const BLADE_DRAWN: StanceId = StanceId(number(&STANCES, "blade_drawn"));
const FLEEING: StanceId = StanceId(number(&STANCES, "fleeing"));
const CONFRONTING: StanceId = StanceId(number(&STANCES, "confronting"));
const STRIKING: StanceId = StanceId(number(&STANCES, "striking"));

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

struct Tasked {
    walk: TaskId,
    sit: TaskId,
    gallop_away: TaskId,
    loose_arrows: TaskId,
}

pub struct Medieval {
    world: Arc<World>,
}

/// What the universe shares with each of its characters.
struct World {
    names: Vocabulary,
    ids: Ids,
    tasks: Tasked,
    tree: Tree,
    memory: Retention,
}

/// A blade is half forgotten after 8 seconds.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the ticks of a second are a few"
)]
const HALF_LIFE: NonZeroU32 = NonZeroU32::MIN.saturating_add(8 * TICKS_PER_SECOND as u32 - 1);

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

impl Medieval {
    pub fn new() -> Result<Self, TreeError> {
        let mut names = Vocabulary::default();
        let mut fact = |name| names.facts.declare(name);
        let ids = Ids {
            threat: fact("threat")?,
            threat_distance: fact("threat_distance")?,
            courage: fact("courage")?,
            health: fact("health")?,
            has_horse: fact("has_horse")?,
            arrows: fact("arrows")?,
        };
        let mut task = |name| names.tasks.declare(name);
        let tasks = Tasked {
            walk: task("walk")?,
            sit: task("sit")?,
            gallop_away: task("gallop_away")?,
            loose_arrows: task("loose_arrows")?,
        };
        let tree = TreeBuilder::new(&names, tree()).build()?;
        let capacity = NonZeroUsize::MIN.saturating_add(3);
        let memory = Retention::new(HALF_LIFE, Score::new(0.1), capacity).map_err(|_| {
            TreeError::BadNumber {
                state: "memory".to_owned(),
                fact: "half_life".to_owned(),
            }
        })?;
        Ok(Self {
            world: Arc::new(World {
                names,
                ids,
                tasks,
                tree,
                memory,
            }),
        })
    }

    pub fn names(&self) -> &Vocabulary {
        &self.world.names
    }

    pub fn tree(&self) -> &Tree {
        &self.world.tree
    }

    pub fn facts<'a>(&'a self, villager: &'a Villager) -> impl Facts + 'a {
        Knows {
            ids: &self.world.ids,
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
