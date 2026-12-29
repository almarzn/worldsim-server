//! The officers: they patrol, search where they are sent and chase whoever they take for a suspect.

use std::cmp::Ordering;
use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::Arc;

use worldsim_core::ai::{
    Ai, Condition, FactId, Facts, Input, Memory, Pick, Retention, Run, Score, StateDef, Status,
    TaskId, Tasks, Trace, Tree, TreeBuilder, TreeError, Utility, Vocabulary,
};
use worldsim_core::{
    Character, Description, EntityState, Errand, ErrandId, Go, KindId, LookId, Order, Record,
    Sense, Sight, TICKS_PER_SECOND, Tick, Vec3, Word,
};

use crate::mind::{Dice, STAY, Words, look_of, sight_of};
use crate::{
    OFFICER, OFFICER_HURT, ON_PATROL, PURSUING, SEARCH, SEARCHING, SUSPECT_CAUGHT, SUSPECT_SEEN,
    USUAL, WEAPON_SEEN, holds_weapon, ticks,
};

/// Meters per second.
const PATROL_SPEED: f32 = 1.4;
const SEARCH_SPEED: f32 = 3.0;
const PURSUE_SPEED: f32 = 4.0;
/// Meters: how near an officer comes to where it is going.
const NEAR: f32 = 2.0;

/// An officer is sure of where a suspect is for as long as this after it last saw it: the half-life of its memory, with
/// this certainty as the least that it believes.
const TRAIL: NonZeroU32 = ticks(5);
const BELIEVED: f32 = 0.5;
/// How many looks one officer keeps track of.
const CAPACITY: NonZeroUsize = NonZeroUsize::MIN.saturating_add(3);

/// Ticks between two words of an officer about itself, and at least between two about a suspect.
const PATROL_NEWS: u64 = 10 * TICKS_PER_SECOND;
const SUSPECT_NEWS: u64 = 3 * TICKS_PER_SECOND;
/// Ticks that a point of a search is worth walking to.
const PATIENCE: u64 = 8 * TICKS_PER_SECOND;
/// Ticks of searching inside the disk after which there is nothing more to do.
const THOROUGH: u64 = 20 * TICKS_PER_SECOND;

/// A suspect without a weapon in hand, seen this near, in meters, for this many ticks, is caught.
const HELD_WITHIN: f32 = 3.0;
const HELD_FOR: u64 = 5 * TICKS_PER_SECOND;
/// Ticks since it last saw a suspect after which it does not hold them any more: 1 s, more than from a look to the next.
const OUT_OF_HAND: u64 = TICKS_PER_SECOND;
/// Ticks that an officer lets someone be after it caught them, unless they take out a weapon.
const LET_BE: u64 = 60 * TICKS_PER_SECOND;

const SEARCH_DICE: u64 = 0x7365_6172_6368_0001;

struct Ids {
    suspect: FactId,
    errand: FactId,
}

struct Tasked {
    patrol: TaskId,
    search: TaskId,
    pursue: TaskId,
}

/// What all officers share.
pub(crate) struct Force {
    ids: Ids,
    tasks: Tasked,
    pub(crate) tree: Tree,
    memory: Retention,
}

impl Force {
    pub(crate) fn new() -> Result<Self, TreeError> {
        let mut names = Vocabulary::default();
        let ids = Ids {
            suspect: names.facts.declare("suspect")?,
            errand: names.facts.declare("errand")?,
        };
        let tasks = Tasked {
            patrol: names.tasks.declare("patrol")?,
            search: names.tasks.declare("search")?,
            pursue: names.tasks.declare("pursue")?,
        };
        let tree = TreeBuilder::new(&names, tree()).build()?;
        let memory = Retention::new(TRAIL, Score::new(BELIEVED), CAPACITY).map_err(|_| {
            TreeError::BadNumber {
                state: "memory".to_owned(),
                fact: "half_life".to_owned(),
            }
        })?;
        Ok(Self {
            ids,
            tasks,
            tree,
            memory,
        })
    }
}

fn tree() -> StateDef {
    let leaf = |name, weight| {
        StateDef::leaf(name)
            .task(name)
            .utility(Utility::<&str>::new(Score::new(weight), Vec::new()))
    };
    let best = Pick::Best {
        keep_bonus: Score::ZERO,
    };
    StateDef::group(
        "root",
        best,
        [
            leaf("patrol", 0.3),
            leaf("search", 0.6).when(Condition::AtLeast("errand", 1.0)),
            leaf("pursue", 1.0).when(Condition::AtLeast("suspect", BELIEVED)),
        ],
    )
}

/// What an officer knew of one look when it saw it.
///
/// Of two that wear the same at the same time, the greater is kept: one seen with a weapon, then the nearer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Glimpsed {
    /// It has been seen with a weapon. Else only an errand makes it a suspect.
    pub(crate) armed: bool,
    /// In meters.
    pub(crate) distance: f32,
    pub(crate) sight: Sight,
}

impl Ord for Glimpsed {
    fn cmp(&self, other: &Self) -> Ordering {
        let (a, b) = (self.sight.place, other.sight.place);
        self.armed
            .cmp(&other.armed)
            .then_with(|| other.distance.total_cmp(&self.distance))
            .then_with(|| a.x.total_cmp(&b.x))
            .then_with(|| a.y.total_cmp(&b.y))
            .then_with(|| a.z.total_cmp(&b.z))
    }
}

impl PartialOrd for Glimpsed {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Glimpsed {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Glimpsed {}

/// The errand that an officer is on.
pub(crate) struct Search {
    pub(crate) errand: Errand,
    /// Draws the points to walk to.
    pub(crate) dice: Dice,
    /// The point it walks to, and since when.
    pub(crate) goal: Option<(Vec3, Tick)>,
    /// The last tick that it was searching at, without a break since.
    pub(crate) counted: Option<Tick>,
    /// Ticks of searching inside the disk.
    pub(crate) spent: u64,
}

impl Search {
    fn new(errand: Errand, seed: u64) -> Self {
        let ErrandId(id) = errand.id;
        let [low, high] = [0, 64]
            .map(|shift| u64::try_from((id >> shift) & u128::from(u64::MAX)).unwrap_or_default());
        Self {
            errand,
            dice: Dice(seed ^ SEARCH_DICE ^ low ^ high.rotate_left(32)),
            goal: None,
            counted: None,
            spent: 0,
        }
    }

    /// A point of the disk, each part of it as likely as another of the same size.
    fn point(&mut self) -> Vec3 {
        let far = self.errand.radius * self.dice.roll().sqrt();
        let (sin, cos) = (std::f32::consts::TAU * self.dice.roll()).sin_cos();
        let center = self.errand.sight.place;
        Vec3::new(center.x + far * cos, center.y + far * sin, center.z)
    }
}

fn flat(from: Vec3, to: Vec3) -> f32 {
    (to.x - from.x).hypot(to.y - from.y)
}

/// What an officer goes by. A passer-by in the same clothes as a player is not taken for them.
fn described(sight: &Sight) -> Description {
    Description {
        kind: sight.kind,
        look: sight.look,
    }
}

pub(crate) struct Officer {
    pub(crate) force: Arc<Force>,
    seed: u64,
    /// The suspects, by what they wear: an officer never knows who they are.
    pub(crate) memory: Memory<LookId, Glimpsed>,
    /// The one it is after, as of its last thought.
    pub(crate) chasing: Option<Description>,
    /// Since when it has the suspect that it is after within reach.
    pub(crate) held_since: Option<Tick>,
    /// The last one it caught, and until when it lets them be.
    pub(crate) caught: Option<(Description, Tick)>,
    /// Who hurt it without a weapon, as they were at that moment, until it has told.
    pub(crate) hurt_by: Option<Sight>,
    pub(crate) search: Option<Search>,
    /// The last errand it took, over or not.
    pub(crate) asked: Option<ErrandId>,
    pub(crate) thought: Option<Tick>,
    pub(crate) patrol_news: Option<Tick>,
    pub(crate) suspect_news: Option<Tick>,
    words: Words,
    pub(crate) run: Run,
}

impl Officer {
    pub(crate) fn new(force: Arc<Force>, seed: u64) -> Self {
        let memory = Memory::new(force.memory);
        Self {
            force,
            seed,
            memory,
            chasing: None,
            held_since: None,
            caught: None,
            hurt_by: None,
            search: None,
            asked: None,
            thought: None,
            patrol_news: None,
            suspect_news: None,
            words: Words::default(),
            run: Run::default(),
        }
    }

    /// Who its errand is about, for as long as the errand counts.
    fn named(&self, now: Tick) -> Option<Description> {
        let errand = &self.search.as_ref()?.errand;
        (now < errand.until).then_some(described(&errand.sight))
    }

    /// Who it is looking for.
    fn wanted(&self) -> Option<Description> {
        let errand = self.search.as_ref().map(|search| &search.errand);
        self.chasing
            .or_else(|| errand.map(|errand| described(&errand.sight)))
    }

    /// Whether it lets be whoever it saw like this.
    fn lets_be(&self, now: Tick, sight: &Sight) -> bool {
        !holds_weapon(sight.stance)
            && self
                .caught
                .is_some_and(|(who, until)| who == described(sight) && now < until)
    }

    /// Whether it has had the suspect within reach for long enough.
    fn catches(&mut self, now: Tick, own: &EntityState, suspect: &Sight) -> bool {
        let held = !holds_weapon(suspect.stance)
            && now.0.saturating_sub(suspect.at.0) <= OUT_OF_HAND
            && flat(own.position, suspect.place) <= HELD_WITHIN;
        if !held {
            self.held_since = None;
            return false;
        }
        let since = *self.held_since.get_or_insert(now);
        now.0.saturating_sub(since.0) >= HELD_FOR
    }

    /// Lets the world know that it caught the suspect, and is through with them.
    fn catch(&mut self, now: Tick, suspect: Sight) {
        self.words.say(Word::News {
            topic: SUSPECT_CAUGHT,
            sight: Some(suspect),
        });
        if self.named(now) == Some(described(&suspect))
            && let Some(search) = self.search.take()
        {
            self.words.say(Word::Ended {
                errand: search.errand.id,
                done: true,
            });
        }
        self.caught = Some((described(&suspect), Tick(now.0 + LET_BE)));
        self.held_since = None;
    }

    /// The suspect to go after: the surest, then the nearest.
    fn suspect(&self, now: Tick) -> Option<(Score, Glimpsed)> {
        let named = self.named(now);
        self.memory
            .all(now)
            .filter(|(Trace { known, .. }, _)| {
                (known.armed || named == Some(described(&known.sight)))
                    && !self.lets_be(now, &known.sight)
            })
            .max_by(|(a, sure_a), (b, sure_b)| {
                sure_a
                    .get()
                    .total_cmp(&sure_b.get())
                    .then_with(|| b.known.distance.total_cmp(&a.known.distance))
                    .then_with(|| b.subject.cmp(&a.subject))
            })
            .map(|(trace, sure)| (sure, trace.known))
    }

    /// Lets the world know that it is there, and where the suspect is.
    fn report(&mut self, now: Tick, suspect: Option<Sight>) {
        let due = self.patrol_news.get_or_insert(now);
        if now >= *due {
            self.words.say(Word::News {
                topic: ON_PATROL,
                sight: None,
            });
            // It keeps its pace, and says it once however long it was not asked to think.
            while *due <= now {
                due.0 += PATROL_NEWS;
            }
        }
        // Only what it has seen since its last thought: it may remember a suspect that is gone.
        let fresh = suspect.filter(|sight| self.thought.is_none_or(|thought| sight.at > thought));
        let rested = self
            .suspect_news
            .is_none_or(|told| now.0.saturating_sub(told.0) >= SUSPECT_NEWS);
        // An offence is told at once, as of when it happened: a case that ends in between must not open again.
        if let Some(sight) = self.hurt_by.take() {
            self.words.say(Word::News {
                topic: OFFICER_HURT,
                sight: Some(sight),
            });
            self.suspect_news = Some(now);
        } else if let Some(sight) = fresh
            && rested
        {
            self.words.say(Word::News {
                topic: if holds_weapon(sight.stance) {
                    WEAPON_SEEN
                } else {
                    SUSPECT_SEEN
                },
                sight: Some(sight),
            });
            self.suspect_news = Some(now);
        }
    }
}

impl Character for Officer {
    fn kind(&self) -> KindId {
        OFFICER
    }

    fn save(&self, now: Tick) -> Record {
        self.remember(now)
    }

    fn notice(&mut self, now: Tick, own: &EntityState, other: &EntityState, sense: Sense) {
        if other.kind == OFFICER || sense == Sense::Hearing {
            return;
        }
        let seen = Description {
            kind: other.kind,
            look: look_of(other),
        };
        let armed = sense == Sense::Pain || holds_weapon(other.stance);
        if !(armed || self.wanted() == Some(seen)) {
            return;
        }
        if sense == Sense::Pain && !holds_weapon(other.stance) {
            self.hurt_by = Some(sight_of(other, now));
        }
        if armed && self.caught.is_some_and(|(who, _)| who == seen) {
            self.caught = None;
        }
        // A weapon that was put away is not forgotten.
        let armed = armed
            || self
                .memory
                .recall(seen.look, now)
                .is_some_and(|(trace, _)| trace.known.armed);
        let (from, to) = (own.position, other.position);
        self.memory.learn(Trace {
            subject: seen.look,
            known: Glimpsed {
                armed,
                distance: flat(from, to).hypot(to.z - from.z),
                sight: sight_of(other, now),
            },
            at: now,
            certainty: Score::ONE,
        });
    }

    fn think(&mut self, now: Tick, own: &EntityState) -> Order {
        self.memory.forget_faded(now);
        if self
            .search
            .as_ref()
            .is_some_and(|search| now >= search.errand.until)
        {
            self.search = None;
        }
        // It did not live while it was on its way to another server, so that time counts for nothing.
        if self
            .thought
            .is_some_and(|thought| now.0.saturating_sub(thought.0) > OUT_OF_HAND)
        {
            self.held_since = None;
            if let Some(search) = &mut self.search {
                search.counted = None;
            }
        }
        let mut suspect = self.suspect(now);
        self.report(now, suspect.map(|(_, known)| known.sight));
        let chasing = suspect.map(|(_, known)| described(&known.sight));
        if chasing != self.chasing {
            self.held_since = None;
        }
        if let Some((_, known)) = suspect
            && self.catches(now, own, &known.sight)
        {
            self.catch(now, known.sight);
            suspect = self.suspect(now);
        }
        self.chasing = suspect.map(|(_, known)| described(&known.sight));
        self.thought = Some(now);

        let facts = Knows {
            ids: &self.force.ids,
            suspect: suspect.map_or(0.0, |(sure, _)| sure.get()),
            errand: f32::from(u8::from(self.search.is_some())),
        };
        let mut doing = Doing {
            tasks: &self.force.tasks,
            now,
            at: own.position,
            suspect: suspect.map(|(_, known)| known.sight.place),
            search: &mut self.search,
            words: &mut self.words,
            order: STAY,
        };
        let input = Input {
            now,
            facts: &facts,
            events: &[],
        };
        self.force.tree.step(&mut self.run, &input, &mut doing);
        doing.order
    }

    fn ask(&mut self, _now: Tick, errand: &Errand) -> bool {
        if errand.kind != SEARCH {
            return false;
        }
        if self.asked != Some(errand.id) {
            self.asked = Some(errand.id);
            self.search = Some(Search::new(*errand, self.seed));
        }
        true
    }

    fn tell(&mut self) -> Option<Word> {
        self.words.next()
    }

    fn seeks(&self) -> Option<Description> {
        self.wanted()
    }
}

struct Knows<'a> {
    ids: &'a Ids,
    suspect: f32,
    errand: f32,
}

impl Facts for Knows<'_> {
    fn number(&self, fact: FactId) -> f32 {
        if fact == self.ids.suspect {
            self.suspect
        } else if fact == self.ids.errand {
            self.errand
        } else {
            0.0
        }
    }
}

/// The order that the active task gives at this tick.
struct Doing<'a> {
    tasks: &'a Tasked,
    now: Tick,
    at: Vec3,
    /// Where the suspect was last seen.
    suspect: Option<Vec3>,
    search: &'a mut Option<Search>,
    words: &'a mut Words,
    order: Order,
}

impl Doing<'_> {
    fn patrol() -> Order {
        Order {
            go: Go::Wander,
            speed: PATROL_SPEED,
            stance: USUAL,
            wary: false,
        }
    }

    /// Walks from point to point of the disk, until it has been through it for long enough.
    fn search(&mut self) -> Order {
        let Some(search) = self.search.as_mut() else {
            return Self::patrol();
        };
        let inside = flat(self.at, search.errand.sight.place) <= search.errand.radius;
        if let Some(before) = search.counted.replace(self.now)
            && inside
        {
            search.spent += self.now.0.saturating_sub(before.0);
        }
        if search.spent >= THOROUGH {
            self.words.say(Word::Ended {
                errand: search.errand.id,
                done: true,
            });
            *self.search = None;
            return Self::patrol();
        }
        let (now, at) = (self.now, self.at);
        let kept = search.goal.filter(|&(goal, since)| {
            flat(at, goal) > NEAR && now.0.saturating_sub(since.0) < PATIENCE
        });
        let (goal, since) = kept.unwrap_or_else(|| (search.point(), now));
        search.goal = Some((goal, since));
        Order {
            go: Go::To { goal, near: NEAR },
            speed: SEARCH_SPEED,
            stance: SEARCHING,
            wary: true,
        }
    }
}

impl Tasks for Doing<'_> {
    fn forget_all(&mut self) {}
    fn enter(&mut self, _: TaskId) {}
    fn resume(&mut self, _: TaskId) {}

    fn exit(&mut self, task: TaskId) {
        // Time away from the search does not count.
        if task == self.tasks.search
            && let Some(search) = self.search
        {
            search.counted = None;
        }
    }

    fn tick(&mut self, task: TaskId) -> Status {
        self.order = if task == self.tasks.patrol {
            Self::patrol()
        } else if task == self.tasks.search {
            self.search()
        } else if task == self.tasks.pursue {
            self.suspect.map_or(STAY, |goal| Order {
                go: Go::To { goal, near: NEAR },
                speed: PURSUE_SPEED,
                stance: PURSUING,
                wary: true,
            })
        } else {
            STAY
        };
        Status::Running
    }
}
