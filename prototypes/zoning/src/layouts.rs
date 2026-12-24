use crate::map::{EAST, NORTH, Point, SOUTH, WEST, distance};
use crate::random::Random;

pub const CELL: f32 = 100.0;
pub const COLUMNS: usize = ((EAST - WEST) / CELL) as usize;
pub const ROWS: usize = ((NORTH - SOUTH) / CELL) as usize;
pub const CELLS: usize = COLUMNS * ROWS;
/// Width of the shared band, from docs/architecture.md, in cells.
const BAND: usize = 3;

pub fn cell(at: Point) -> usize {
    let column = ((at.0 - WEST) / CELL).clamp(0.0, COLUMNS as f32 - 1.0) as usize;
    let row = ((at.1 - SOUTH) / CELL).clamp(0.0, ROWS as f32 - 1.0) as usize;
    row * COLUMNS + column
}

fn center(cell: usize) -> Point {
    (
        WEST + ((cell % COLUMNS) as f32 + 0.5) * CELL,
        SOUTH + ((cell / COLUMNS) as f32 + 0.5) * CELL,
    )
}

/// What the coordinator knows about the world, averaged over the last seconds.
#[derive(Clone)]
pub struct Census {
    pub people: Vec<f32>,
    /// Crossings per second from a cell to the one on its right, then to the one above it.
    pub flow: Vec<[f32; 2]>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Family {
    Grid,
    Quadtree,
    Cells,
    Voronoi,
    Kd,
}

pub const FAMILIES: [Family; 5] = [
    Family::Grid,
    Family::Quadtree,
    Family::Cells,
    Family::Voronoi,
    Family::Kd,
];

/// The two settings that every adaptive layout is tuned on.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tuning {
    /// How much a border through a crowd costs. For the quadtree, leaves per server.
    pub border: f32,
    /// Busiest server over average server that starts a rebalance.
    pub trigger: f32,
}

impl Family {
    pub fn tunings(self) -> Vec<Tuning> {
        let borders: &[f32] = match self {
            Family::Grid => {
                return vec![Tuning {
                    border: 0.0,
                    trigger: f32::INFINITY,
                }];
            }
            Family::Quadtree => &[1.0, 3.0, 6.0],
            Family::Cells => &[0.3, 1.0, 3.0],
            Family::Voronoi => &[0.5, 2.0, 6.0],
            Family::Kd => &[0.3, 1.0, 3.0, 10.0],
        };
        borders
            .iter()
            .flat_map(|&border| [1.1, 1.2, 1.5, 2.0].map(|trigger| Tuning { border, trigger }))
            .collect()
    }
}

#[derive(Clone)]
enum Shape {
    Labels(Vec<u8>),
    Voronoi {
        centers: Vec<Point>,
        weights: Vec<f32>,
    },
}

#[derive(Clone)]
pub struct Layout {
    pub family: Family,
    pub zones: usize,
    pub tuning: Tuning,
    shape: Shape,
    /// Public zone number of each internal zone.
    names: Vec<u8>,
    /// Axis of each k-d cut, kept so that a rebalance only slides the cuts.
    axes: Vec<bool>,
}

impl Layout {
    pub fn new(family: Family, zones: usize, tuning: Tuning, census: &Census) -> Self {
        let mut layout = Self {
            family,
            zones,
            tuning,
            shape: Shape::Labels(Vec::new()),
            names: (0..zones as u8).collect(),
            axes: Vec::new(),
        };
        layout.shape = match family {
            Family::Grid => Shape::Labels(grid(zones)),
            Family::Quadtree => Shape::Labels(quadtree(zones, tuning.border, census)),
            Family::Kd => {
                let (labels, axes) = kd(zones, tuning.border, census, None);
                layout.axes = axes;
                Shape::Labels(labels)
            }
            Family::Voronoi => voronoi(None, zones, tuning.border, census),
            Family::Cells => {
                let start = voronoi(None, zones, 1.0, census);
                layout.shape = start;
                Shape::Labels(cells(layout.labels(), zones, tuning.border, census))
            }
        };
        layout
    }

    pub fn owner(&self, at: Point) -> u8 {
        self.names[match &self.shape {
            Shape::Labels(labels) => labels[cell(at)] as usize,
            Shape::Voronoi { centers, weights } => nearest(centers, weights, at),
        }]
    }

    pub fn labels(&self) -> Vec<u8> {
        (0..CELLS).map(|c| self.owner(center(c))).collect()
    }

    /// A better layout for this census, or nothing when no real gain is possible.
    pub fn rebalance(&self, census: &Census) -> Option<Self> {
        let old = self.labels();
        let mut next = self.clone();
        next.names = (0..self.zones as u8).collect();
        next.shape = match &self.shape {
            _ if self.family == Family::Grid => return None,
            Shape::Voronoi { centers, weights } => voronoi(
                Some((centers.clone(), weights.clone())),
                self.zones,
                self.tuning.border,
                census,
            ),
            Shape::Labels(_) => Shape::Labels(match self.family {
                Family::Quadtree => quadtree(self.zones, self.tuning.border, census),
                Family::Kd => kd(self.zones, self.tuning.border, census, Some(&self.axes)).0,
                _ => cells(old.clone(), self.zones, self.tuning.border, census),
            }),
        };
        let new = next.labels();
        if busiest(&new, self.zones, census) > 0.95 * busiest(&old, self.zones, census) {
            return None;
        }
        next.names = keep_names(&old, &new, self.zones, census);
        Some(next)
    }
}

fn loads(labels: &[u8], zones: usize, census: &Census) -> Vec<f32> {
    let mut loads = vec![0.0; zones];
    for (label, people) in labels.iter().zip(&census.people) {
        loads[*label as usize] += people;
    }
    loads
}

fn busiest(labels: &[u8], zones: usize, census: &Census) -> f32 {
    loads(labels, zones, census).into_iter().fold(0.0, f32::max)
}

/// Gives each new zone the number of the old zone it shares the most people with.
fn keep_names(old: &[u8], new: &[u8], zones: usize, census: &Census) -> Vec<u8> {
    let mut shared = vec![0.0f32; zones * zones];
    for ((old, new), people) in old.iter().zip(new).zip(&census.people) {
        shared[*new as usize * zones + *old as usize] += people;
    }
    let mut pairs: Vec<usize> = (0..zones * zones).collect();
    pairs.sort_by(|a, b| shared[*b].total_cmp(&shared[*a]).then(a.cmp(b)));
    let (mut names, mut taken) = (vec![u8::MAX; zones], vec![false; zones]);
    for pair in pairs {
        let (new, old) = (pair / zones, pair % zones);
        if names[new] == u8::MAX && !taken[old] {
            names[new] = old as u8;
            taken[old] = true;
        }
    }
    names
}

fn grid(zones: usize) -> Vec<u8> {
    let squareness = |columns: usize| {
        let (w, h) = (
            (EAST - WEST) / columns as f32,
            (NORTH - SOUTH) / (zones / columns) as f32,
        );
        (w / h).max(h / w)
    };
    let columns = (1..=zones)
        .filter(|c| zones.is_multiple_of(*c))
        .min_by(|a, b| squareness(*a).total_cmp(&squareness(*b)))
        .expect("at least one zone");
    let rows = zones / columns;
    (0..CELLS)
        .map(|c| ((c / COLUMNS * rows / ROWS) * columns + c % COLUMNS * columns / COLUMNS) as u8)
        .collect()
}

/// Splits the heaviest square until there are enough, then hands them out along a Hilbert curve.
fn quadtree(zones: usize, leaves_per_server: f32, census: &Census) -> Vec<u8> {
    const SIDE: usize = 320;
    const SMALLEST: usize = 10;
    let weigh = |x: usize, y: usize, side: usize| -> f32 {
        (y..(y + side).min(ROWS))
            .map(|r| {
                census.people[r * COLUMNS + x..r * COLUMNS + (x + side).min(COLUMNS)]
                    .iter()
                    .sum::<f32>()
            })
            .sum()
    };
    let mut leaves = vec![(weigh(0, 0, SIDE), 0, 0, SIDE)];
    while (leaves.len() as f32) < leaves_per_server * zones as f32 {
        let heaviest = (0..leaves.len())
            .filter(|&i| leaves[i].3 / 2 >= SMALLEST)
            .max_by(|&a, &b| leaves[a].0.total_cmp(&leaves[b].0));
        let Some(i) = heaviest else { break };
        let (_, x, y, side) = leaves.swap_remove(i);
        let half = side / 2;
        for (x, y) in [(x, y), (x + half, y), (x, y + half), (x + half, y + half)] {
            if y < ROWS {
                leaves.push((weigh(x, y, half), x, y, half));
            }
        }
    }
    leaves.sort_by_key(|&(_, x, y, side)| hilbert(x + side / 2, y + side / 2));
    let weights: Vec<f32> = leaves.iter().map(|l| l.0).collect();
    let mut labels = vec![0; CELLS];
    for (&(_, x, y, side), server) in leaves.iter().zip(share_out(&weights, zones)) {
        for r in y..(y + side).min(ROWS) {
            labels[r * COLUMNS + x..r * COLUMNS + (x + side).min(COLUMNS)].fill(server);
        }
    }
    labels
}

/// Cuts a line of weights into parts so that the heaviest part is as light as possible.
fn share_out(weights: &[f32], parts: usize) -> Vec<u8> {
    let fill = |limit: f32| {
        let (mut part, mut sum) = (0usize, 0.0);
        let labels: Vec<usize> = weights
            .iter()
            .map(|w| {
                if sum + w > limit && sum > 0.0 {
                    part += 1;
                    sum = 0.0;
                }
                sum += w;
                part
            })
            .collect();
        labels
    };
    let (mut low, mut high) = (0.0, weights.iter().sum::<f32>() + 1.0);
    for _ in 0..40 {
        let middle = (low + high) / 2.0;
        if fill(middle).last().is_some_and(|p| *p < parts) {
            high = middle
        } else {
            low = middle
        }
    }
    fill(high).into_iter().map(|p| p as u8).collect()
}

fn hilbert(x: usize, y: usize) -> usize {
    let (mut x, mut y, mut index, mut side) = (x as isize, y as isize, 0, 256);
    while side > 0 {
        let (rx, ry) = ((x & side > 0) as isize, (y & side > 0) as isize);
        index += side * side * ((3 * rx) ^ ry);
        if ry == 0 {
            if rx == 1 {
                (x, y) = (511 - x, 511 - y);
            }
            std::mem::swap(&mut x, &mut y);
        }
        side /= 2;
    }
    index as usize
}

/// Cuts the map in two again and again, each time where few people live near the cut.
fn kd(zones: usize, border: f32, census: &Census, axes: Option<&[bool]>) -> (Vec<u8>, Vec<bool>) {
    let mut labels = vec![0; CELLS];
    let mut chosen = vec![false; 2 * zones];
    let mut stack = vec![(0, 0, COLUMNS, ROWS, 0, zones, 1)];
    while let Some((x, y, w, h, first, count, node)) = stack.pop() {
        if count == 1 {
            for r in y..y + h {
                labels[r * COLUMNS + x..r * COLUMNS + x + w].fill(first as u8);
            }
            continue;
        }
        let vertical = axes.map_or(w >= h, |a| a[node]);
        chosen.resize(chosen.len().max(2 * node + 2), false);
        chosen[node] = vertical;
        let length = if vertical { w } else { h };
        let mut slices = vec![0.0; length];
        for r in 0..h {
            for c in 0..w {
                slices[if vertical { c } else { r }] += census.people[(y + r) * COLUMNS + x + c];
            }
        }
        let total: f32 = slices.iter().sum::<f32>() + 1e-6;
        let low = count / 2;
        let (mut best, mut cut, mut before) = (f32::INFINITY, length / 2, 0.0);
        for at in 1..length {
            before += slices[at - 1];
            let smallest = 2 * BAND;
            if at < smallest.min(length / 2) || length - at < smallest.min(length / 2) {
                continue;
            }
            let heavier = (before / low as f32).max((total - before) / (count - low) as f32)
                * count as f32
                / total;
            let near: f32 = slices[at.saturating_sub(BAND)..(at + BAND).min(length)]
                .iter()
                .sum();
            let cost = heavier + border * near / total;
            if cost < best {
                (best, cut) = (cost, at);
            }
        }
        let (a, b) = if vertical {
            ((x, y, cut, h), (x + cut, y, w - cut, h))
        } else {
            ((x, y, w, cut), (x, y + cut, w, h - cut))
        };
        stack.push((a.0, a.1, a.2, a.3, first, low, 2 * node));
        stack.push((b.0, b.1, b.2, b.3, first + low, count - low, 2 * node + 1));
    }
    (labels, chosen)
}

fn nearest(centers: &[Point], weights: &[f32], at: Point) -> usize {
    let (mut best, mut zone) = (f32::INFINITY, 0);
    for (i, (c, w)) in centers.iter().zip(weights).enumerate() {
        let d = (c.0 - at.0).powi(2) + (c.1 - at.1).powi(2) - w;
        if d < best {
            (best, zone) = (d, i);
        }
    }
    zone
}

/// Share of the people who live within the band of another zone.
fn band_share(labels: &[u8], census: &Census) -> f32 {
    let (mut near, mut total) = (0.0, 0.0);
    for (c, people) in census.people.iter().enumerate().filter(|(_, p)| **p > 0.01) {
        let (x, y) = (c % COLUMNS, c / COLUMNS);
        total += people;
        let (left, right) = (x.saturating_sub(BAND), (x + BAND).min(COLUMNS - 1));
        let (down, up) = (y.saturating_sub(BAND), (y + BAND).min(ROWS - 1));
        let around = [
            y * COLUMNS + left,
            y * COLUMNS + right,
            down * COLUMNS + x,
            up * COLUMNS + x,
        ];
        near += people * around.iter().filter(|&&n| labels[n] != labels[c]).count() as f32;
    }
    near / total
}

/// Moves centers toward crowds and weights toward balance, and keeps the best try.
fn voronoi(
    warm: Option<(Vec<Point>, Vec<f32>)>,
    zones: usize,
    border: f32,
    census: &Census,
) -> Shape {
    let rounds = if warm.is_some() { 40 } else { 200 };
    let pull = if warm.is_some() { 0.1 } else { 0.3 };
    let crowded: Vec<(Point, f32)> = census
        .people
        .iter()
        .enumerate()
        .filter(|(_, p)| **p > 0.01)
        .map(|(c, p)| (center(c), *p))
        .collect();
    let total: f32 = crowded.iter().map(|c| c.1).sum();
    let (mut centers, mut weights) =
        warm.unwrap_or_else(|| (spread_centers(&crowded, zones), vec![0.0; zones]));
    let mut best = (f32::INFINITY, centers.clone(), weights.clone());
    for _ in 0..rounds {
        let mut sums = vec![(0.0, 0.0, 0.0); zones];
        for &(at, people) in &crowded {
            let s = &mut sums[nearest(&centers, &weights, at)];
            *s = (s.0 + people, s.1 + people * at.0, s.2 + people * at.1);
        }
        let mean = total / zones as f32;
        let peak = sums.iter().map(|s| s.0).fold(0.0, f32::max) / mean;
        let labels: Vec<u8> = (0..CELLS)
            .map(|c| nearest(&centers, &weights, center(c)) as u8)
            .collect();
        let cost = peak + border * band_share(&labels, census);
        if cost < best.0 {
            best = (cost, centers.clone(), weights.clone());
        }
        let before = centers.clone();
        for i in 0..zones {
            let (people, x, y) = sums[i];
            let gap = (0..zones)
                .filter(|j| *j != i)
                .map(|j| distance(before[i], before[j]))
                .fold(f32::INFINITY, f32::min);
            weights[i] += 0.15 * gap * gap * ((mean - people) / mean).clamp(-1.0, 1.0);
            if people > 0.0 {
                centers[i].0 += pull * (x / people - centers[i].0);
                centers[i].1 += pull * (y / people - centers[i].1);
            }
        }
    }
    Shape::Voronoi {
        centers: best.1,
        weights: best.2,
    }
}

fn spread_centers(crowded: &[(Point, f32)], zones: usize) -> Vec<Point> {
    let mut random = Random(11);
    let mut centers: Vec<Point> = Vec::new();
    while centers.len() < zones {
        let far = |at: Point| {
            centers
                .iter()
                .map(|c| distance(*c, at))
                .fold(20_000.0, f32::min)
        };
        let chances: Vec<f32> = crowded.iter().map(|(at, p)| p * far(*at)).collect();
        let mut draw = random.unit() * chances.iter().sum::<f32>();
        let pick = chances.iter().position(|c| {
            draw -= c;
            draw <= 0.0
        });
        centers.push(crowded[pick.unwrap_or(crowded.len() - 1)].0);
    }
    centers
}

/// Hands single cells over between neighbors while that lowers the cost of borders and overload.
fn cells(mut labels: Vec<u8>, zones: usize, border: f32, census: &Census) -> Vec<u8> {
    let crowd = blur(&census.people);
    let mean = census.people.iter().sum::<f32>() / zones as f32;
    let across = |a: usize, b: usize| {
        let (low, high) = (a.min(b), a.max(b));
        let (length, flow) = match high - low {
            1 => (0.5, census.flow[low][0]),
            COLUMNS => (0.5, census.flow[low][1]),
            _ => (0.35, 0.0),
        };
        length * (0.002 + (crowd[a] + crowd[b]) / 2.0) + flow
    };
    let mut loads = loads(&labels, zones, census);
    let overload = |load: f32| ((load / mean - 1.0).max(0.0) * 4.0).powi(2) * mean;
    for round in 0..60 {
        let mut moved = 0;
        for step in 0..CELLS {
            let c = if round % 2 == 0 {
                step
            } else {
                CELLS - 1 - step
            };
            let (x, y) = (c % COLUMNS, c / COLUMNS);
            let mut sides = [(0u8, 0.0f32); 8];
            let mut count = 0;
            let mut cut_cost = 0.0;
            let around = (y.saturating_sub(1)..=(y + 1).min(ROWS - 1))
                .flat_map(|r| {
                    (x.saturating_sub(1)..=(x + 1).min(COLUMNS - 1)).map(move |k| r * COLUMNS + k)
                })
                .filter(|n| *n != c);
            for n in around {
                let cost = across(c, n);
                cut_cost += cost;
                match sides[..count].iter_mut().find(|s| s.0 == labels[n]) {
                    Some(side) => side.1 += cost,
                    None => {
                        sides[count] = (labels[n], cost);
                        count += 1;
                    }
                }
            }
            let own = labels[c];
            if count == 1 && sides[0].0 == own {
                continue;
            }
            let people = census.people[c];
            let kept = sides[..count]
                .iter()
                .find(|s| s.0 == own)
                .map_or(0.0, |s| s.1);
            let cost = |zone: u8, links: f32| {
                let load = loads[zone as usize];
                let (without, with) = if zone == own {
                    (load - people, load)
                } else {
                    (load, load + people)
                };
                overload(with) - overload(without) + border * (cut_cost - links)
            };
            let stay = cost(own, kept);
            let best = sides[..count]
                .iter()
                .filter(|s| s.0 != own)
                .map(|s| (cost(s.0, s.1), s.0))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, zone)) = best.filter(|b| b.0 < stay - 1e-4) {
                loads[own as usize] -= people;
                loads[zone as usize] += people;
                labels[c] = zone;
                moved += 1;
            }
        }
        if moved == 0 {
            break;
        }
    }
    labels
}

/// People within the band of a border that would pass through each cell, per cell of border.
fn blur(people: &[f32]) -> Vec<f32> {
    let width = 2 * BAND + 1;
    let pass =
        |from: &[f32], stride: usize, position: &dyn Fn(usize) -> (usize, usize)| -> Vec<f32> {
            (0..CELLS)
                .map(|c| {
                    let (at, end) = position(c);
                    (at.saturating_sub(BAND)..=(at + BAND).min(end - 1))
                        .map(|p| from[c + p * stride - at * stride])
                        .sum::<f32>()
                })
                .collect()
        };
    let across = pass(people, 1, &|c| (c % COLUMNS, COLUMNS));
    let both = pass(&across, COLUMNS, &|c| (c / COLUMNS, ROWS));
    both.into_iter().map(|p| p / width as f32).collect()
}
