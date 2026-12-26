//! What the characters see and hear.

use std::cmp::Ordering;

use worldsim_core::{Description, EntityState, Sense, Signs, TICKS_PER_SECOND, Universe, Vec3};
use worldsim_navigation::Collisions;

use crate::Body;

/// Ticks from one look of a character to its next: 5 looks per second.
pub(crate) const LOOK_EVERY: u64 = TICKS_PER_SECOND / 5;
/// Where the eyes are, as a share of the height of the body: 1.6 m of 1.8 m.
const EYES: f32 = 8.0 / 9.0;
/// The cosine of the widest angle from the heading that is still seen: 100 degrees.
const WIDEST: f32 = -0.173_648_18;
/// The most rays of one look, so that a crowd in which all are worth a look costs no more.
const RAYS: usize = 4;
/// The rays that those who are sought cannot take from the others: someone with a weapon still shows in a crowd that
/// fits the description.
const RAYS_FOR_OTHERS: usize = 2;
/// The side of a cell, in meters.
pub(crate) const CELL: f32 = 16.0;
/// Entities noticed from farther than this are few, and every look goes through them all.
const FAR: f32 = 64.0;
/// From how far one who seeks someone notices whoever fits, whatever their signs.
const SOUGHT: f32 = 40.0;

/// Row, then column.
type Cell = (i32, i32);

struct Shown {
    state: EntityState,
    signs: Signs,
}

/// One entity that may be seen, if a ray says so.
struct Glimpse<'a> {
    sought: bool,
    heard: bool,
    distance: f32,
    state: &'a EntityState,
}

/// The entities of one tick that can be noticed at all, by where they are.
pub(crate) struct Noteworthy {
    /// In the order of the cells.
    near: Vec<(Cell, Shown)>,
    far: Vec<Shown>,
    /// The farthest that any of the near ones is noticed from.
    reach: f32,
    /// Those who fit a description that is sought, whatever their signs. In the order of the descriptions, then of the
    /// cells.
    sought: Vec<((Description, Cell), Shown)>,
}

/// The eyes of a body that stands on `feet`.
pub(crate) fn eyes(body: Body, feet: Vec3) -> Vec3 {
    Vec3::new(feet.x, feet.y, feet.z + body.height() * EYES)
}

/// The row or column of the cell that `value` is in.
pub(crate) fn along(value: f32) -> i32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a map is a few kilometers wide"
    )]
    let cell = (value / CELL).floor() as i32;
    cell
}

fn cell_of(position: Vec3) -> Cell {
    (along(position.y), along(position.x))
}

/// The entries of `sorted` in the cells within `reach` of `at`, and some that are farther. `key` is how a cell is
/// written in `sorted`.
fn within<K: Ord + Copy>(
    sorted: &[(K, Shown)],
    key: impl Fn(Cell) -> K,
    at: Vec3,
    reach: f32,
) -> impl Iterator<Item = &Shown> {
    let columns = (along(at.x - reach), along(at.x + reach));
    (along(at.y - reach)..=along(at.y + reach)).flat_map(move |row| {
        let (first, last) = (key((row, columns.0)), key((row, columns.1)));
        let start = sorted.partition_point(|(entry, _)| *entry < first);
        sorted[start..]
            .iter()
            .take_while(move |(entry, _)| *entry <= last)
            .map(|(_, shown)| shown)
    })
}

impl Noteworthy {
    /// `sought` is whom someone seeks in this tick, in order. Without any, no look is asked for.
    pub(crate) fn new(
        universe: &dyn Universe,
        states: &[EntityState],
        sought: &[Description],
    ) -> Self {
        let mut fitting = Vec::new();
        let mut near = Vec::new();
        let mut far = Vec::new();
        let mut reach: f32 = 0.0;
        for &state in states {
            let signs = universe.signs(&state);
            if !sought.is_empty() {
                let fits = Description {
                    kind: state.kind,
                    look: universe.look(&state),
                };
                if sought.binary_search(&fits).is_ok() {
                    let shown = Shown { state, signs };
                    fitting.push(((fits, cell_of(state.position)), shown));
                }
            }
            if !(signs.seen > 0.0 || signs.heard > 0.0) {
                continue;
            }
            let shown = Shown { state, signs };
            let range = signs.seen.max(signs.heard);
            if range > FAR {
                far.push(shown);
            } else {
                reach = reach.max(range);
                near.push((cell_of(state.position), shown));
            }
        }
        near.sort_by_key(|(cell, shown)| (*cell, shown.state.id));
        fitting.sort_by_key(|(key, shown)| (*key, shown.state.id));
        Self {
            near,
            far,
            reach,
            sought: fitting,
        }
    }

    /// Everything close enough to be noticed from `at` by its signs, and some that is not.
    fn around(&self, at: Vec3) -> impl Iterator<Item = &Shown> {
        within(&self.near, |cell| cell, at, self.reach).chain(&self.far)
    }

    /// Whether `state` is among those who fit.
    fn is_listed(&self, whom: Description, state: &EntityState) -> bool {
        let wanted = ((whom, cell_of(state.position)), state.id);
        self.sought
            .binary_search_by_key(&wanted, |(key, shown)| (*key, shown.state.id))
            .is_ok()
    }

    /// One look around by the entity `own`. Calls `notice` once for each entity that it notices.
    ///
    /// The rays go first to those that would not be noticed without one, nearest first. Whoever fits what it `seeks`
    /// comes before them, for all rays but [`RAYS_FOR_OTHERS`].
    pub(crate) fn look(
        &self,
        collisions: &dyn Collisions,
        body: Body,
        own: &EntityState,
        wary: bool,
        seeks: Option<Description>,
        notice: impl FnMut(&EntityState, Sense),
    ) {
        // Two versions of one look: most seek nothing, and pay nothing for those who do. With one version, a tick of
        // 5,000 fleeing characters took 17.2 ms instead of 16.1.
        if seeks.is_some() {
            self.glance::<true>(collisions, body, own, wary, seeks, notice);
        } else {
            self.glance::<false>(collisions, body, own, wary, seeks, notice);
        }
    }

    fn glance<'a, const SEEKING: bool>(
        &'a self,
        collisions: &dyn Collisions,
        body: Body,
        own: &EntityState,
        wary: bool,
        seeks: Option<Description>,
        mut notice: impl FnMut(&EntityState, Sense),
    ) {
        let (sin, cos) = own.heading.sin_cos();
        let mut glimpses: Vec<Glimpse> = Vec::new();
        let mut consider = |shown: &'a Shown, listed: bool| {
            let other = &shown.state;
            if other.id == own.id {
                return;
            }
            let (east, north, up) = (
                other.position.x - own.position.x,
                other.position.y - own.position.y,
                other.position.z - own.position.z,
            );
            let distance = (east * east + north * north + up * up).sqrt();
            let sought =
                SEEKING && (listed || seeks.is_some_and(|whom| self.is_listed(whom, other)));
            // Those who fit and are close are all taken from their own list, and only from there.
            if listed != (sought && distance <= SOUGHT) {
                return;
            }
            // One without any signs is here only because it is sought: it is not even heard from no distance.
            let heard = distance <= shown.signs.heard
                && (!SEEKING || shown.signs.heard > 0.0 || shown.signs.seen > 0.0);
            if (listed || distance <= shown.signs.seen)
                && (wary || east * cos + north * sin >= WIDEST * east.hypot(north))
            {
                glimpses.push(Glimpse {
                    sought,
                    heard,
                    distance,
                    state: other,
                });
            } else if heard {
                notice(other, Sense::Hearing);
            }
        };
        if let Some(whom) = seeks {
            for shown in within(&self.sought, |cell| (whom, cell), own.position, SOUGHT) {
                consider(shown, true);
            }
        }
        for shown in self.around(own.position) {
            consider(shown, false);
        }
        // Only the ones that get a ray need to come first.
        let first = |a: &Glimpse, b: &Glimpse| {
            let by_fit = if SEEKING {
                b.sought.cmp(&a.sought)
            } else {
                Ordering::Equal
            };
            by_fit
                .then(a.heard.cmp(&b.heard))
                .then(a.distance.total_cmp(&b.distance))
                .then(a.state.id.cmp(&b.state.id))
        };
        if glimpses.len() > RAYS {
            if SEEKING {
                glimpses.sort_unstable_by(first);
                let sought = glimpses.partition_point(|glimpse| glimpse.sought);
                let taken = sought.min(RAYS - RAYS_FOR_OTHERS);
                glimpses[taken..].rotate_left(sought - taken);
            } else {
                glimpses.select_nth_unstable_by(RAYS - 1, first);
            }
        }
        for (number, glimpse) in glimpses.into_iter().enumerate() {
            let seen = number < RAYS
                && collisions
                    .first_hit(eyes(body, own.position), eyes(body, glimpse.state.position))
                    .is_none();
            if seen {
                notice(glimpse.state, Sense::Sight);
            } else if glimpse.heard {
                notice(glimpse.state, Sense::Hearing);
            }
        }
    }
}
