//! From the elements of OpenStreetMap to outlines in meters.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use geo::{
    BoundingRect, Contains, Coord, Intersects, LineString, Orient, Polygon, Rect, orient::Direction,
};
use osmpbf::{Element, ElementReader, RelMemberType};
use worldsim_navigation::Way;

use super::{
    Area, MapError, ORIGIN, point,
    tags::{Direction as Allowed, Outline, Street, Tags},
};

pub(super) struct Building {
    pub outline: Polygon,
    /// Meters from the ground.
    pub bottom: f64,
    pub top: f64,
}

pub(super) struct Wall {
    pub from: Coord,
    pub to: Coord,
    /// Meters.
    pub height: f64,
}

/// A way that crosses water.
pub(super) struct Bridge {
    pub line: LineString,
    /// Meters.
    pub width: f64,
}

#[derive(Default)]
pub(super) struct Features {
    pub buildings: Vec<Building>,
    pub walls: Vec<Wall>,
    pub water: Vec<Polygon>,
    pub bridges: Vec<Bridge>,
    /// The streets, cut where they meet.
    pub streets: Vec<Way>,
}

struct Relation {
    outline: Outline,
    outer: Vec<i64>,
    inner: Vec<i64>,
}

/// Reads what `area` holds.
pub(super) fn read(extract: &Path, area: Area) -> Result<Features, MapError> {
    let relations = read_relations(extract)?;
    let mut reader = Reader {
        area: Rect::new((area.west, area.south), (area.east, area.north)),
        members: relations
            .iter()
            .flat_map(|relation| relation.outer.iter().chain(&relation.inner))
            .copied()
            .collect(),
        nodes: HashMap::new(),
        openings: HashSet::new(),
        ways: HashMap::new(),
        walls: Vec::new(),
        streets: Vec::new(),
        coast: false,
        features: Features::default(),
    };
    for_each(extract, |element| match element {
        Element::Node(node) => {
            let tags = Tags(node.tags().collect());
            reader.node(node.id(), node.lat(), node.lon(), &tags);
        }
        Element::DenseNode(node) => {
            let tags = Tags(node.tags().collect());
            reader.node(node.id(), node.lat(), node.lon(), &tags);
        }
        Element::Way(way) => {
            let tags = Tags(way.tags().collect());
            reader.way(way.id(), way.refs().collect(), &tags);
        }
        Element::Relation(_) => {}
    })?;
    if reader.coast {
        return Err(MapError::Coast);
    }
    for relation in &relations {
        reader.relation(relation);
    }
    reader.build_walls();
    reader.cut_streets();
    Ok(reader.features)
}

fn for_each(extract: &Path, action: impl FnMut(Element<'_>)) -> Result<(), MapError> {
    ElementReader::from_path(extract)
        .and_then(|reader| reader.for_each(action))
        .map_err(MapError::Extract)
}

/// Reads the outlines that are made of several ways.
fn read_relations(extract: &Path) -> Result<Vec<Relation>, MapError> {
    let mut relations = Vec::new();
    for_each(extract, |element| {
        let Element::Relation(relation) = element else {
            return;
        };
        let tags = Tags(relation.tags().collect());
        if !tags.has("type", &["multipolygon"]) {
            return;
        }
        let Some(outline) = tags.outline() else {
            return;
        };
        let members = |inner: bool| {
            relation
                .members()
                .filter(|member| member.member_type == RelMemberType::Way)
                .filter(|member| matches!(member.role(), Ok("inner")) == inner)
                .map(|member| member.member_id)
                .collect()
        };
        relations.push(Relation {
            outline,
            outer: members(false),
            inner: members(true),
        });
    })?;
    Ok(relations)
}

/// Meters east and north of [`ORIGIN`]. Off by less than 0.2% over the whole extract.
fn project(latitude: f64, longitude: f64) -> Coord {
    const EARTH_RADIUS: f64 = 6_371_008.8;
    Coord {
        x: (longitude - ORIGIN.1).to_radians() * ORIGIN.0.to_radians().cos() * EARTH_RADIUS,
        y: (latitude - ORIGIN.0).to_radians() * EARTH_RADIUS,
    }
}

/// Holds what the ways and the relations refer to. An extract lists the nodes, then the ways.
struct Reader {
    area: Rect,
    /// Ways that a relation needs.
    members: HashSet<i64>,
    nodes: HashMap<i64, Coord>,
    /// Nodes where one can go through a wall.
    openings: HashSet<i64>,
    ways: HashMap<i64, Vec<i64>>,
    /// The nodes of each wall, and its height.
    walls: Vec<(Vec<i64>, f64)>,
    /// The nodes of each street.
    streets: Vec<(Vec<i64>, Street)>,
    coast: bool,
    features: Features,
}

impl Reader {
    fn node(&mut self, id: i64, latitude: f64, longitude: f64, tags: &Tags) {
        self.nodes.insert(id, project(latitude, longitude));
        if tags.is_opening() {
            self.openings.insert(id);
        }
    }

    fn way(&mut self, id: i64, nodes: Vec<i64>, tags: &Tags) {
        if tags.has("natural", &["coastline"]) {
            self.coast |= self.line(&nodes).is_some();
        }
        if tags.get("highway").is_some() {
            self.openings.extend(&nodes);
            if let Some(width) = tags.bridge_width()
                && let Some(line) = self.line(&nodes)
            {
                self.features.bridges.push(Bridge { line, width });
            }
        }
        if let Some(street) = tags.street() {
            self.streets.push((nodes.clone(), street));
        }
        if tags.has("barrier", &["wall", "city_wall"]) {
            let height = tags.meters("height").unwrap_or(2.0);
            self.walls.push((nodes.clone(), height));
        }
        if nodes.len() > 3
            && nodes.first() == nodes.last()
            && let Some(outline) = tags.outline()
            && let Some(line) = self.line(&nodes)
        {
            self.outline(outline, &Polygon::new(line, Vec::new()));
        }
        if self.members.contains(&id) {
            self.ways.insert(id, nodes);
        }
    }

    /// The line through `nodes`, if it touches the area. The extract lacks some of the nodes
    /// around its border.
    fn line(&self, nodes: &[i64]) -> Option<LineString> {
        let points: Option<Vec<Coord>> = nodes
            .iter()
            .map(|node| self.nodes.get(node).copied())
            .collect();
        points
            .map(LineString::new)
            .filter(|line| self.touches(line))
    }

    fn touches(&self, line: &LineString) -> bool {
        line.bounding_rect()
            .is_some_and(|bounds| bounds.intersects(&self.area))
    }

    fn outline(&mut self, kind: Outline, outline: &Polygon) {
        // Contributors draw them either way round, and a union needs them all the same.
        let outline = outline.orient(Direction::Default);
        match kind {
            Outline::Building { bottom, top } => self.features.buildings.push(Building {
                outline,
                bottom,
                top,
            }),
            Outline::Water => self.features.water.push(outline),
        }
    }

    fn relation(&mut self, relation: &Relation) {
        let holes = self.rings(&relation.inner);
        for outer in self.rings(&relation.outer) {
            let outer = Polygon::new(outer, Vec::new());
            let holes = holes
                .iter()
                // Not every point: a hole can touch the outline.
                .filter(|hole| hole.points().any(|point| outer.contains(&point)))
                .cloned()
                .collect();
            let (outer, _) = outer.into_inner();
            if self.touches(&outer) {
                self.outline(relation.outline, &Polygon::new(outer, holes));
            }
        }
    }

    /// Joins ways end to end into closed rings. A ring with a missing way is left out.
    fn rings(&self, ways: &[i64]) -> Vec<LineString> {
        let mut left: Vec<Vec<i64>> = ways
            .iter()
            .filter_map(|way| self.ways.get(way).cloned())
            .filter(|nodes| nodes.len() > 1)
            .collect();
        let mut rings = Vec::new();
        while let Some(mut ring) = left.pop() {
            while ring.first() != ring.last() {
                let end = ring.last();
                let next = left
                    .iter()
                    .position(|way| way.first() == end || way.last() == end);
                let Some(next) = next else {
                    break;
                };
                let mut way = left.remove(next);
                if way.first() != end {
                    way.reverse();
                }
                ring.extend(&way[1..]);
            }
            let points: Option<Vec<Coord>> = ring
                .iter()
                .map(|node| self.nodes.get(node).copied())
                .collect();
            if let Some(points) = points
                && points.len() > 3
                && ring.first() == ring.last()
            {
                rings.push(LineString::new(points));
            }
        }
        rings
    }

    /// Cuts each street at the nodes that it shares with a street or passes twice, and keeps the pieces that are
    /// wholly inside the area.
    fn cut_streets(&mut self) {
        let mut uses: HashMap<i64, u32> = HashMap::new();
        for (nodes, _) in &self.streets {
            for &node in nodes {
                *uses.entry(node).or_default() += 1;
            }
        }
        for (nodes, street) in &self.streets {
            let mut from = 0;
            for to in 1..nodes.len() {
                if to + 1 < nodes.len() && uses[&nodes[to]] < 2 {
                    continue;
                }
                let piece = &nodes[from..=to];
                from = to;
                let line: Option<Vec<_>> = piece
                    .iter()
                    .map(|node| {
                        let &at = self.nodes.get(node)?;
                        self.area.intersects(&at).then(|| point(at.x, at.y, 0.0))
                    })
                    .collect();
                let Some(mut line) = line else {
                    continue;
                };
                let mut ends = [piece[0], piece[piece.len() - 1]].map(i64::cast_unsigned);
                if street.direction == Allowed::Backward {
                    line.reverse();
                    ends.reverse();
                }
                self.features.streets.push(Way {
                    line,
                    ends,
                    speed: street.speed,
                    both_ways: street.direction == Allowed::Both,
                });
            }
        }
    }

    fn build_walls(&mut self) {
        /// Half of the width of an opening, in meters.
        const OPENING: f64 = 1.0;
        for (nodes, height) in &self.walls {
            for ends in nodes.windows(2) {
                let Some(line) = self.line(ends) else {
                    continue;
                };
                let [from, to] = [line.0[0], line.0[1]];
                let length = (to - from).x.hypot((to - from).y);
                let [skip, keep] = [ends[0], ends[1]].map(|node| {
                    if self.openings.contains(&node) {
                        OPENING / length
                    } else {
                        0.0
                    }
                });
                if length > 0.0 && skip + keep < 1.0 {
                    self.features.walls.push(Wall {
                        from: from + (to - from) * skip,
                        to: to - (to - from) * keep,
                        height: *height,
                    });
                }
            }
        }
    }
}
