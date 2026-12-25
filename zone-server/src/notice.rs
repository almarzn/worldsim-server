//! What the characters see and hear.

use worldsim_core::{EntityState, LookId, Sense, Signs, TICKS_PER_SECOND, Universe, Vec3};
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
/// The side of a cell, in meters.
const CELL: f32 = 16.0;
/// Entities noticed from farther than this are few, and every look goes through them all.
const FAR: f32 = 64.0;
/// From how far one who seeks a look notices who has it, whatever their signs.
const SOUGHT: f32 = 40.0;

/// Row, then column.
type Cell = (i32, i32);

struct Shown {
    state: EntityState,
    signs: Signs,
    /// Only if someone seeks it in this tick.
    look: Option<LookId>,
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
    /// Those with a look that is sought, whatever their signs. In the order of the looks, then of the cells.
    sought: Vec<((LookId, Cell), Shown)>,
}

fn along(value: f32) -> i32 {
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
    /// `sought` are the looks that someone seeks in this tick, in order. Without any, no look is asked for.
    pub(crate) fn new(universe: &dyn Universe, states: &[EntityState], sought: &[LookId]) -> Self {
        let mut with_look = Vec::new();
        let mut near = Vec::new();
        let mut far = Vec::new();
        let mut reach: f32 = 0.0;
        for &state in states {
            let signs = universe.signs(&state);
            let look = if sought.is_empty() {
                None
            } else {
                Some(universe.look(&state)).filter(|look| sought.binary_search(look).is_ok())
            };
            if let Some(look) = look {
                let shown = Shown {
                    state,
                    signs,
                    look: Some(look),
                };
                with_look.push(((look, cell_of(state.position)), shown));
            }
            if !(signs.seen > 0.0 || signs.heard > 0.0) {
                continue;
            }
            let shown = Shown { state, signs, look };
            let range = signs.seen.max(signs.heard);
            if range > FAR {
                far.push(shown);
            } else {
                reach = reach.max(range);
                near.push((cell_of(state.position), shown));
            }
        }
        near.sort_by_key(|(cell, shown)| (*cell, shown.state.id));
        with_look.sort_by_key(|(key, shown)| (*key, shown.state.id));
        Self {
            near,
            far,
            reach,
            sought: with_look,
        }
    }

    /// Everything close enough to be noticed from `at` by its signs, and some that is not.
    fn around(&self, at: Vec3) -> impl Iterator<Item = &Shown> {
        within(&self.near, |cell| cell, at, self.reach).chain(&self.far)
    }

    /// One look around by the entity `own`. Calls `notice` once for each entity that it notices.
    ///
    /// The rays go first to those of the look that it `seeks`, then to those that would not be noticed without one,
    /// nearest first.
    pub(crate) fn look(
        &self,
        collisions: &dyn Collisions,
        body: Body,
        own: &EntityState,
        wary: bool,
        seeks: Option<LookId>,
        mut notice: impl FnMut(&EntityState, Sense),
    ) {
        let (sin, cos) = own.heading.sin_cos();
        let mut glimpses: Vec<Glimpse> = Vec::new();
        // Those of the sought look that are close are all taken from their own list, and only from there.
        let close = seeks.into_iter().flat_map(|look| {
            within(&self.sought, move |cell| (look, cell), own.position, SOUGHT)
                .map(|shown| (shown, true))
        });
        let others = self.around(own.position).map(|shown| (shown, false));
        for (shown, listed) in close.chain(others) {
            let other = &shown.state;
            if other.id == own.id {
                continue;
            }
            let (east, north, up) = (
                other.position.x - own.position.x,
                other.position.y - own.position.y,
                other.position.z - own.position.z,
            );
            let distance = (east * east + north * north + up * up).sqrt();
            let sought = seeks.is_some() && shown.look == seeks;
            if listed != (sought && distance <= SOUGHT) {
                continue;
            }
            // One without any signs is here only because it is sought: it is not even heard from no distance.
            let heard = distance <= shown.signs.heard
                && (shown.signs.heard > 0.0 || shown.signs.seen > 0.0);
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
        }
        // Only the ones that get a ray need to come first.
        let first = |a: &Glimpse, b: &Glimpse| {
            b.sought
                .cmp(&a.sought)
                .then(a.heard.cmp(&b.heard))
                .then(a.distance.total_cmp(&b.distance))
                .then(a.state.id.cmp(&b.state.id))
        };
        if glimpses.len() > RAYS {
            glimpses.select_nth_unstable_by(RAYS - 1, first);
        }
        let eyes = |feet: Vec3| Vec3::new(feet.x, feet.y, feet.z + body.height() * EYES);
        for (number, glimpse) in glimpses.into_iter().enumerate() {
            let seen = number < RAYS
                && collisions
                    .first_hit(eyes(own.position), eyes(glimpse.state.position))
                    .is_none();
            if seen {
                notice(glimpse.state, Sense::Sight);
            } else if glimpse.heard {
                notice(glimpse.state, Sense::Hearing);
            }
        }
    }
}
