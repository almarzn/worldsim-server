use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::path::Path;

pub const WEST: f32 = -14_000.0;
pub const SOUTH: f32 = -14_000.0;
pub const EAST: f32 = 18_000.0;
pub const NORTH: f32 = 10_000.0;

pub type Point = (f32, f32);

pub fn distance(a: Point, b: Point) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

#[derive(Clone, Copy)]
pub struct Edge {
    pub to: u32,
    pub length: f32,
    /// Meters per second.
    pub limit: f32,
    pub motorway: bool,
}

struct Segment {
    from: u32,
    edge: Edge,
}

/// For each node, the edge that leads toward one destination.
pub struct Tree {
    pub target: u32,
    next: Vec<u32>,
}

pub struct Network {
    pub nodes: Vec<Point>,
    first: Vec<u32>,
    pub edges: Vec<Edge>,
    incoming_first: Vec<u32>,
    incoming: Vec<(u32, u32)>,
    usable: Vec<bool>,
    lookup: HashMap<(i32, i32), Vec<u32>>,
}

const LOOKUP: f32 = 200.0;

fn offsets(count: usize, keys: impl Iterator<Item = u32>) -> Vec<u32> {
    let mut first = vec![0u32; count + 1];
    keys.for_each(|k| first[k as usize + 1] += 1);
    for i in 0..count {
        first[i + 1] += first[i];
    }
    first
}

impl Network {
    fn new(nodes: Vec<Point>, mut segments: Vec<Segment>) -> Self {
        segments.sort_by_key(|s| s.from);
        let first = offsets(nodes.len(), segments.iter().map(|s| s.from));
        let mut incoming: Vec<(u32, u32, u32)> = segments
            .iter()
            .enumerate()
            .map(|(i, s)| (s.edge.to, s.from, i as u32))
            .collect();
        incoming.sort();
        let incoming_first = offsets(nodes.len(), incoming.iter().map(|e| e.0));
        let mut network = Self {
            usable: vec![false; nodes.len()],
            nodes,
            first,
            edges: segments.into_iter().map(|s| s.edge).collect(),
            incoming_first,
            incoming: incoming.into_iter().map(|e| (e.1, e.2)).collect(),
            lookup: HashMap::new(),
        };
        network.keep_mutually_reachable();
        network
    }

    /// Keeps the nodes that can both reach the town center and be reached from it.
    fn keep_mutually_reachable(&mut self) {
        let start = (0..self.nodes.len())
            .filter(|&n| self.out(n as u32).len() > 2)
            .min_by(|&a, &b| {
                distance(self.nodes[a], (0.0, 0.0)).total_cmp(&distance(self.nodes[b], (0.0, 0.0)))
            })
            .expect("the map has junctions") as u32;
        let flood = |step: &dyn Fn(u32) -> Vec<u32>| {
            let mut seen = vec![false; self.nodes.len()];
            let mut stack = vec![start];
            seen[start as usize] = true;
            while let Some(n) = stack.pop() {
                for m in step(n) {
                    if !std::mem::replace(&mut seen[m as usize], true) {
                        stack.push(m);
                    }
                }
            }
            seen
        };
        let reached = flood(&|n| self.out(n).map(|e| self.edges[e].to).collect());
        let reaching = flood(&|n| self.inward(n).iter().map(|e| e.0).collect());
        self.usable = reached
            .iter()
            .zip(&reaching)
            .map(|(a, b)| *a && *b)
            .collect();
        for (n, &(x, y)) in self.nodes.iter().enumerate() {
            if self.usable[n] {
                self.lookup
                    .entry(((x / LOOKUP) as i32, (y / LOOKUP) as i32))
                    .or_default()
                    .push(n as u32);
            }
        }
    }

    fn out(&self, n: u32) -> std::ops::Range<usize> {
        self.first[n as usize] as usize..self.first[n as usize + 1] as usize
    }

    fn inward(&self, n: u32) -> &[(u32, u32)] {
        &self.incoming
            [self.incoming_first[n as usize] as usize..self.incoming_first[n as usize + 1] as usize]
    }

    pub fn nearest(&self, p: Point) -> u32 {
        let (cx, cy) = ((p.0 / LOOKUP) as i32, (p.1 / LOOKUP) as i32);
        for radius in 1..200 {
            let best = (cx - radius..=cx + radius)
                .flat_map(|x| (cy - radius..=cy + radius).map(move |y| (x, y)))
                .filter_map(|c| self.lookup.get(&c))
                .flatten()
                .min_by(|&&a, &&b| {
                    distance(self.nodes[a as usize], p)
                        .total_cmp(&distance(self.nodes[b as usize], p))
                });
            if let Some(&n) = best {
                return n;
            }
        }
        panic!("no road near {p:?}")
    }

    /// The motorway nodes farthest to the south-west and to the north-east.
    pub fn motorway_ends(&self) -> [u32; 2] {
        let ends: Vec<u32> = (0..self.nodes.len() as u32)
            .filter(|&n| self.usable[n as usize] && self.out(n).any(|e| self.edges[e].motorway))
            .collect();
        let along = |n: &u32| self.nodes[*n as usize].0 + self.nodes[*n as usize].1;
        let low = ends.iter().min_by(|a, b| along(a).total_cmp(&along(b)));
        let high = ends.iter().max_by(|a, b| along(a).total_cmp(&along(b)));
        [*low.expect("a motorway"), *high.expect("a motorway")]
    }

    pub fn tree(&self, target: u32) -> Tree {
        let mut next = vec![u32::MAX; self.nodes.len()];
        let mut cost = vec![f32::INFINITY; self.nodes.len()];
        let mut queue = BinaryHeap::from([Reverse((0u32, target))]);
        cost[target as usize] = 0.0;
        while let Some(Reverse((key, n))) = queue.pop() {
            if key > (cost[n as usize] * 100.0) as u32 {
                continue;
            }
            for &(from, edge) in self.inward(n) {
                let e = self.edges[edge as usize];
                let total = cost[n as usize] + e.length / e.limit;
                if total < cost[from as usize] {
                    cost[from as usize] = total;
                    next[from as usize] = edge;
                    queue.push(Reverse(((total * 100.0) as u32, from)));
                }
            }
        }
        Tree { target, next }
    }

    /// Shortest walk between two close nodes, as edges in reverse order.
    pub fn walk(&self, start: u32, goal: u32) -> Option<Vec<u32>> {
        let end = self.nodes[goal as usize];
        let mut best: HashMap<u32, (f32, u32, u32)> =
            HashMap::from([(start, (0.0, u32::MAX, start))]);
        let mut queue = BinaryHeap::from([Reverse((0u32, start))]);
        let mut visited = 0;
        while let Some(Reverse((_, n))) = queue.pop() {
            if n == goal {
                let (mut path, mut at) = (Vec::new(), goal);
                while at != start {
                    let (_, edge, from) = best[&at];
                    path.push(edge);
                    at = from;
                }
                return Some(path);
            }
            visited += 1;
            if visited > 30_000 {
                return None;
            }
            let so_far = best[&n].0;
            for edge in self.out(n) {
                let e = self.edges[edge];
                let total = so_far + e.length;
                if best.get(&e.to).is_none_or(|b| total < b.0) {
                    best.insert(e.to, (total, edge as u32, n));
                    let guess = total + distance(self.nodes[e.to as usize], end);
                    queue.push(Reverse(((guess * 10.0) as u32, e.to)));
                }
            }
        }
        None
    }
}

impl Tree {
    pub fn next(&self, node: u32) -> Option<u32> {
        (node != self.target).then(|| self.next[node as usize])
    }
}

pub struct Map {
    pub drive: Network,
    pub walk: Network,
    pub homes: Vec<Point>,
    pub square: Point,
    pub runway: [Point; 2],
}

fn read_words(path: &Path) -> Vec<[u8; 4]> {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    bytes.as_chunks::<4>().0.to_vec()
}

fn read_points(words: &[[u8; 4]]) -> Vec<Point> {
    words
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[x, y]| (f32::from_le_bytes(*x), f32::from_le_bytes(*y)))
        .collect()
}

/// Links each motorway lane that leaves the map to the closest lane that enters it.
fn turn_around_at_map_edge(nodes: &[Point], drive: &mut Vec<Segment>) {
    let (mut leaves, mut enters) = (vec![false; nodes.len()], vec![false; nodes.len()]);
    for s in drive.iter() {
        leaves[s.from as usize] = true;
        enters[s.edge.to as usize] = true;
    }
    let ends = |from: bool, to: bool| {
        let mut found: Vec<u32> = drive
            .iter()
            .filter(|s| s.edge.motorway)
            .flat_map(|s| [s.from, s.edge.to])
            .filter(|&n| leaves[n as usize] == from && enters[n as usize] == to)
            .collect();
        found.sort();
        found.dedup();
        found
    };
    let (exits, entries) = (ends(false, true), ends(true, false));
    for exit in exits {
        let gap = |n: &u32| distance(nodes[exit as usize], nodes[*n as usize]);
        if let Some(&entry) = entries
            .iter()
            .min_by(|a, b| gap(a).total_cmp(&gap(b)))
            .filter(|n| gap(n) < 300.0)
        {
            let edge = Edge {
                to: entry,
                length: gap(&entry).max(0.1),
                limit: 14.0,
                motorway: false,
            };
            drive.push(Segment { from: exit, edge });
        }
    }
}

impl Map {
    pub fn load(dir: &Path) -> Self {
        let words = read_words(&dir.join("graph.bin"));
        let count = u32::from_le_bytes(words[0]) as usize;
        let nodes = read_points(&words[2..2 + 2 * count]);
        let (mut drive, mut walk) = (Vec::new(), Vec::new());
        for row in words[2 + 2 * count..].as_chunks::<5>().0 {
            let [a, b, class, speed, oneway] = row.map(u32::from_le_bytes);
            let edge = |to, limit: f32| Edge {
                to,
                length: distance(nodes[a as usize], nodes[b as usize]).max(0.1),
                limit,
                motorway: class == 0,
            };
            if class <= 5 {
                let limit = speed.max(20) as f32 / 3.6;
                drive.push(Segment {
                    from: a,
                    edge: edge(b, limit),
                });
                if oneway == 0 {
                    drive.push(Segment {
                        from: b,
                        edge: edge(a, limit),
                    });
                }
            }
            if class >= 2 {
                walk.push(Segment {
                    from: a,
                    edge: edge(b, 1.0),
                });
                walk.push(Segment {
                    from: b,
                    edge: edge(a, 1.0),
                });
            }
        }
        turn_around_at_map_edge(&nodes, &mut drive);
        let places = read_points(&read_words(&dir.join("places.bin")));
        Self {
            drive: Network::new(nodes.clone(), drive),
            walk: Network::new(nodes, walk),
            homes: read_points(&read_words(&dir.join("buildings.bin"))),
            square: places[0],
            runway: [places[1], places[2]],
        }
    }
}
