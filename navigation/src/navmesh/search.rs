use std::{cmp::Ordering, collections::BinaryHeap, collections::HashMap};

use rapier3d::math::Vector;

use super::Navmesh;

/// The edge between two polygons of a path, as seen by who crosses it.
#[derive(Clone, Copy)]
pub(super) struct Portal {
    pub left: Vector,
    pub right: Vector,
}

/// Twice the area of a triangle on the map, positive when `a`, `b`, `c` turn left.
pub(super) fn turn(a: Vector, b: Vector, c: Vector) -> f32 {
    (b - a).truncate().perp_dot((c - a).truncate())
}

/// The point of a segment nearest to `point` on the map.
pub(super) fn nearest_on(start: Vector, end: Vector, point: Vector) -> Vector {
    let way = (end - start).truncate();
    let share = (point - start).truncate().dot(way) / way.length_squared().max(f32::MIN_POSITIVE);
    start + (end - start) * share.clamp(0.0, 1.0)
}

/// The point of a portal that makes the way from `from` to `to` the shortest.
fn crossing(from: Vector, to: Vector, left: Vector, right: Vector) -> Vector {
    let edge = (right - left).truncate();
    let along = |point: Vector| (point - left).truncate().dot(edge) / edge.length_squared();
    let away = |point: Vector| turn(left, right, point).abs();
    // As light on a mirror: the nearer end pulls more.
    let share = (along(from) * away(to) + along(to) * away(from)) / (away(from) + away(to));
    // Not finite when both ends are in line with the portal.
    let share = if share.is_finite() {
        share
    } else {
        along(from)
    };
    // Still not finite for a portal without a width. A cost that is not a number would let the
    // search go around in circles.
    let share = if share.is_finite() { share } else { 0.0 };
    left + (right - left) * share.clamp(0.0, 1.0)
}

/// How a search reached a polygon.
struct Visit {
    cost: f32,
    point: Vector,
    /// The polygon before it, and the link taken from there.
    from: Option<(u32, Portal)>,
}

struct Open {
    /// The cost so far plus the straight distance left.
    estimate: f32,
    cost: f32,
    polygon: u32,
}

impl Ord for Open {
    /// The best one is the greatest. Between equals, the lowest number, so the order never varies.
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .estimate
            .total_cmp(&self.estimate)
            .then(other.polygon.cmp(&self.polygon))
            .then(other.cost.total_cmp(&self.cost))
    }
}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Open {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Open {}

impl Navmesh {
    /// The portals to cross, in order, found with A*.
    pub(super) fn corridor(
        &self,
        (first, start): (u32, Vector),
        (last, end): (u32, Vector),
    ) -> Option<Vec<Portal>> {
        if self.polygons[first as usize].island != self.polygons[last as usize].island {
            return None;
        }
        let mut visits = HashMap::from([(
            first,
            Visit {
                cost: 0.0,
                point: start,
                from: None,
            },
        )]);
        let mut open = BinaryHeap::from([Open {
            estimate: start.distance(end),
            cost: 0.0,
            polygon: first,
        }]);
        while let Some(Open { cost, polygon, .. }) = open.pop() {
            if polygon == last {
                break;
            }
            let here = &visits[&polygon];
            if cost > here.cost {
                continue;
            }
            let here = here.point;
            for link in self.links_of(polygon) {
                let point = crossing(here, end, link.left, link.right);
                let cost = cost + here.distance(point);
                if visits.get(&link.to).is_some_and(|known| known.cost <= cost) {
                    continue;
                }
                let portal = Portal {
                    left: link.left,
                    right: link.right,
                };
                visits.insert(
                    link.to,
                    Visit {
                        cost,
                        point,
                        from: Some((polygon, portal)),
                    },
                );
                open.push(Open {
                    estimate: cost + point.distance(end),
                    cost,
                    polygon: link.to,
                });
            }
        }
        let mut portals = Vec::new();
        let mut polygon = last;
        while let Some((previous, portal)) = visits.get(&polygon)?.from {
            portals.push(portal);
            polygon = previous;
        }
        portals.reverse();
        Some(portals)
    }
}

/// The shortest way through the portals, as if a string was pulled tight.
///
/// This is the funnel algorithm: it keeps the widest view from the last turn, and turns where
/// the view closes.
pub(super) fn pull(start: Vector, portals: &[Portal], end: Vector) -> Vec<Vector> {
    let last = Portal {
        left: end,
        right: end,
    };
    let portal = |i: usize| portals.get(i).copied().unwrap_or(last);
    let mut points = vec![start];
    let mut apex = start;
    let (mut left, mut right) = (start, start);
    let (mut left_at, mut right_at) = (0, 0);
    let mut i = 0;
    while i <= portals.len() {
        let next = portal(i);
        if turn(apex, right, next.right) >= 0.0 {
            if same(apex, right) || turn(apex, left, next.right) < 0.0 {
                right = next.right;
                right_at = i;
            } else {
                // The right side passes the left one: turn there.
                apex = left;
                points.push(apex);
                right = apex;
                right_at = left_at;
                i = left_at + 1;
                continue;
            }
        }
        if turn(apex, left, next.left) <= 0.0 {
            if same(apex, left) || turn(apex, right, next.left) > 0.0 {
                left = next.left;
                left_at = i;
            } else {
                apex = right;
                points.push(apex);
                left = apex;
                left_at = right_at;
                i = right_at + 1;
                continue;
            }
        }
        i += 1;
    }
    points.push(end);
    points.dedup_by(|a, b| same(*a, *b));
    points
}

fn same(a: Vector, b: Vector) -> bool {
    a.truncate() == b.truncate()
}
