use crate::map::{EAST, Map, NORTH, Network, Point, SOUTH, Tree, WEST, distance};
use crate::random::Random;

pub const PLAYERS: usize = 10_000;
pub const STEP: f32 = 0.1;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Still,
    Pedestrian,
    Runner,
    Car,
    Motorbike,
    Plane,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Scenario {
    RushHour,
    Concert,
    GangWar,
    Convoy,
}

pub const SCENARIOS: [Scenario; 4] = [
    Scenario::RushHour,
    Scenario::Concert,
    Scenario::GangWar,
    Scenario::Convoy,
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mix {
    /// The shares of docs/architecture.md.
    Docs,
    /// More vehicles and more planes.
    Action,
}

pub const MIXES: [Mix; 2] = [Mix::Docs, Mix::Action];

impl Mix {
    /// Pedestrian, runner, car, motorbike and plane. The rest stands still.
    fn shares(self, planes: bool) -> [f32; 5] {
        let [walk, run, drive, ride, fly] = match self {
            Mix::Docs => [0.43, 0.02, 0.18, 0.05, 0.02],
            Mix::Action => [0.23, 0.02, 0.45, 0.10, 0.05],
        };
        if planes {
            [walk, run, drive, ride, fly]
        } else {
            [walk, run, drive + fly, ride, 0.0]
        }
    }
}

enum Route {
    Stay,
    Walk(Vec<u32>),
    Follow(usize),
    Crowd(Point),
    Fly(Flight),
}

#[derive(Clone, Copy)]
enum Flight {
    Cruise { goal: Point, left: u8 },
    Approach,
    Final,
    Roll,
    Parked,
    TakeOff,
}

pub struct Player {
    pub kind: Kind,
    pub at: Point,
    pub altitude: f32,
    heading: f32,
    speed: f32,
    pace: f32,
    node: u32,
    edge: u32,
    done: f32,
    wait: f32,
    route: Route,
    convoy: bool,
    fan: bool,
    fighter: Option<Fighter>,
    toward_east: bool,
}

/// Two gangs that meet somewhere, fight, then meet somewhere else.
struct War {
    place: usize,
    moves_at: f32,
}

#[derive(Clone, Copy)]
struct Fighter {
    war: usize,
    side: f32,
    /// The place this player drives to or fights at.
    place: usize,
    fighting: bool,
}

/// Destinations that many players share, computed once for all runs.
pub struct Destinations {
    trees: Vec<Tree>,
    anywhere: std::ops::Range<usize>,
    center: std::ops::Range<usize>,
    motorway: [usize; 2],
    square: usize,
    walk_to_square: Tree,
}

const ANYWHERE: usize = 160;
const CENTER: usize = 40;

impl Destinations {
    pub fn new(map: &Map) -> Self {
        let mut random = Random(7);
        let mut goals: Vec<u32> = (0..ANYWHERE)
            .map(|_| map.drive.nearest(map.homes[random.below(map.homes.len())]))
            .collect();
        goals.extend((0..CENTER).map(|_| {
            map.drive
                .nearest((random.bell() * 900.0, random.bell() * 900.0))
        }));
        goals.extend(map.drive.motorway_ends());
        goals.push(map.drive.nearest(map.square));
        let trees = std::thread::scope(|s| {
            let parts: Vec<_> = goals
                .chunks(goals.len().div_ceil(4))
                .map(|part| s.spawn(|| part.iter().map(|&g| map.drive.tree(g)).collect::<Vec<_>>()))
                .collect();
            parts
                .into_iter()
                .flat_map(|p| p.join().expect("tree thread"))
                .collect()
        });
        Self {
            trees,
            anywhere: 0..ANYWHERE,
            center: ANYWHERE..ANYWHERE + CENTER,
            motorway: [ANYWHERE + CENTER, ANYWHERE + CENTER + 1],
            square: ANYWHERE + CENTER + 2,
            walk_to_square: map.walk.tree(map.walk.nearest(map.square)),
        }
    }
}

pub struct World<'a> {
    map: &'a Map,
    destinations: &'a Destinations,
    scenario: Scenario,
    random: Random,
    pub time: f32,
    pub players: Vec<Player>,
    wars: Vec<War>,
    /// Shooter and target of each shot of the last second.
    pub shots: Vec<(usize, usize)>,
}

const CONCERT_START: f32 = 240.0;
const CONCERT_FANS: usize = 2_000;
const WARS: usize = 20;
const GANG_SIZES: std::ops::RangeInclusive<usize> = 20..=80;
const WAR_LASTS: f32 = 400.0;
const CONVOY: usize = 200;
const RUSH: std::ops::Range<f32> = 180.0..780.0;
const CRUISE_SPEED: f32 = 250.0;
const CRUISE_ALTITUDE: f32 = 900.0;

fn turn(heading: f32, at: Point, goal: Point, limit: f32) -> f32 {
    let wanted = (goal.1 - at.1).atan2(goal.0 - at.0);
    let mut gap = wanted - heading;
    while gap > std::f32::consts::PI {
        gap -= std::f32::consts::TAU;
    }
    while gap < -std::f32::consts::PI {
        gap += std::f32::consts::TAU;
    }
    heading + gap.clamp(-limit, limit)
}

fn approach(value: f32, goal: f32, step: f32) -> f32 {
    value + (goal - value).clamp(-step, step)
}

impl<'a> World<'a> {
    pub fn new(
        map: &'a Map,
        destinations: &'a Destinations,
        scenario: Scenario,
        mix: Mix,
        planes: bool,
        seed: u64,
    ) -> Self {
        let mut world = Self {
            map,
            destinations,
            scenario,
            random: Random(seed),
            time: 0.0,
            players: Vec::with_capacity(PLAYERS),
            wars: Vec::new(),
            shots: Vec::new(),
        };
        let mut kinds = Vec::with_capacity(PLAYERS);
        let moving = [
            Kind::Pedestrian,
            Kind::Runner,
            Kind::Car,
            Kind::Motorbike,
            Kind::Plane,
        ];
        for (kind, share) in moving.into_iter().zip(mix.shares(planes)) {
            kinds.extend(std::iter::repeat_n(
                kind,
                (share * PLAYERS as f32).round() as usize,
            ));
        }
        kinds.resize(PLAYERS, Kind::Still);
        let mut bikes = 0;
        for kind in kinds {
            bikes += (kind == Kind::Motorbike) as usize;
            let convoy = scenario == Scenario::Convoy && kind == Kind::Motorbike && bikes <= CONVOY;
            let player = world.spawn(kind, convoy.then_some(bikes));
            world.players.push(player);
        }
        if scenario == Scenario::GangWar {
            world.raise_gangs();
        }
        world
    }

    /// Gang members come from every kind of player except runners and riders, and drive to fights.
    fn raise_gangs(&mut self) {
        let mut able: Vec<usize> = (0..PLAYERS)
            .filter(|&i| {
                matches!(
                    self.players[i].kind,
                    Kind::Still | Kind::Pedestrian | Kind::Car
                )
            })
            .collect();
        for war in 0..WARS {
            let place = self.battlefield(None);
            let moves_at = self.random.between(100.0, WAR_LASTS);
            self.wars.push(War { place, moves_at });
            for side in [-1.0, 1.0] {
                let span = GANG_SIZES.end() - GANG_SIZES.start() + 1;
                for _ in 0..GANG_SIZES.start() + self.random.below(span) {
                    let member = able.swap_remove(self.random.below(able.len()));
                    let from = self.place(place);
                    let near = (
                        from.0 + self.random.bell() * 600.0,
                        from.1 + self.random.bell() * 600.0,
                    );
                    let node = self.map.drive.nearest(near);
                    let player = &mut self.players[member];
                    player.kind = Kind::Car;
                    player.node = node;
                    player.at = self.map.drive.nodes[node as usize];
                    player.route = Route::Follow(place);
                    player.fighter = Some(Fighter {
                        war,
                        side,
                        place,
                        fighting: false,
                    });
                }
            }
        }
    }

    fn place(&self, tree: usize) -> Point {
        self.map.drive.nodes[self.destinations.trees[tree].target as usize]
    }

    /// The first fight is in town half of the time. The next ones move to a place close by.
    fn battlefield(&mut self, last: Option<usize>) -> usize {
        let Some(last) = last else {
            let range = if self.random.unit() < 0.5 {
                self.destinations.center.clone()
            } else {
                self.destinations.anywhere.clone()
            };
            return range.start + self.random.below(range.len());
        };
        let gap = |tree: &usize| distance(self.place(last), self.place(*tree));
        let mut places: Vec<usize> = (self.destinations.anywhere.start
            ..self.destinations.center.end)
            .filter(|tree| gap(tree) > 300.0)
            .collect();
        places.sort_by(|a, b| gap(a).total_cmp(&gap(b)));
        places[self.random.below(8)]
    }

    /// The war of each player, from 1, or 0 for a player who fights in none.
    pub fn wars(&self) -> Vec<u8> {
        let war = |p: &Player| p.fighter.map_or(0, |f| f.war as u8 + 1);
        self.players.iter().map(war).collect()
    }

    /// Each fighter on site shoots once at a random enemy on site.
    pub fn fire(&mut self) {
        let mut sides = vec![[const { Vec::new() }; 2]; self.wars.len()];
        for (i, player) in self.players.iter().enumerate() {
            if let Some(f) = player.fighter.filter(|f| f.fighting) {
                sides[f.war][(f.side > 0.0) as usize].push(i);
            }
        }
        self.shots.clear();
        for [left, right] in &sides {
            for (shooters, targets) in [(left, right), (right, left)] {
                if !targets.is_empty() {
                    for &shooter in shooters {
                        let target = targets[self.random.below(targets.len())];
                        self.shots.push((shooter, target));
                    }
                }
            }
        }
    }

    /// Half of the players live where buildings are, half gather around the town center.
    fn home(&mut self) -> Point {
        if self.random.unit() < 0.5 {
            return self.map.homes[self.random.below(self.map.homes.len())];
        }
        (self.random.bell() * 2_000.0, self.random.bell() * 2_000.0)
    }

    fn spawn(&mut self, kind: Kind, convoy: Option<usize>) -> Player {
        let home = self.home();
        let mut player = Player {
            kind,
            at: home,
            altitude: 0.0,
            heading: self.random.between(-3.1, 3.1),
            speed: 0.0,
            pace: self.random.between(0.8, 1.3),
            node: 0,
            edge: u32::MAX,
            done: 0.0,
            wait: self.random.between(0.0, 20.0),
            route: Route::Stay,
            convoy: convoy.is_some(),
            fan: false,
            fighter: None,
            toward_east: self.random.unit() < 0.5,
        };
        match kind {
            Kind::Still | Kind::Pedestrian => player.node = self.map.walk.nearest(home),
            Kind::Car => player.node = self.map.drive.nearest(home),
            Kind::Runner | Kind::Motorbike => {
                let west = self.destinations.trees[self.destinations.motorway[0]].target;
                let mut path = vec![west];
                let east = &self.destinations.trees[self.destinations.motorway[1]];
                while let Some(edge) = east.next(path[path.len() - 1]) {
                    path.push(self.map.drive.edges[edge as usize].to);
                }
                player.node = path[self.random.below(path.len())];
                if let Some(rank) = convoy {
                    player.node = west;
                    player.toward_east = true;
                    player.pace = 1.0;
                    player.wait = rank as f32 * 0.04;
                }
            }
            Kind::Plane => {
                player.at = (
                    self.random.between(WEST, EAST),
                    self.random.between(SOUTH, NORTH),
                );
                player.speed = CRUISE_SPEED;
                player.altitude = CRUISE_ALTITUDE;
                player.route = Route::Fly(Flight::Cruise {
                    goal: self.waypoint(),
                    left: self.random.below(8) as u8,
                });
            }
        }
        if kind != Kind::Plane {
            player.at = self.network(kind).nodes[player.node as usize];
        }
        player
    }

    fn network(&self, kind: Kind) -> &'a Network {
        match kind {
            Kind::Still | Kind::Pedestrian => &self.map.walk,
            _ => &self.map.drive,
        }
    }

    fn waypoint(&mut self) -> Point {
        let margin = 2_000.0;
        (
            self.random.between(WEST + margin, EAST - margin),
            self.random.between(SOUTH + margin, NORTH - margin),
        )
    }

    pub fn step(&mut self) {
        let mut players = std::mem::take(&mut self.players);
        let concert = self.scenario == Scenario::Concert;
        if concert && self.time < CONCERT_START && self.time + STEP >= CONCERT_START {
            self.call_fans(&mut players);
        }
        self.time += STEP;
        for war in 0..self.wars.len() {
            if self.time >= self.wars[war].moves_at {
                self.wars[war].place = self.battlefield(Some(self.wars[war].place));
                self.wars[war].moves_at += WAR_LASTS;
            }
        }
        for player in &mut players {
            self.advance(player);
        }
        self.players = players;
    }

    /// Players on foot come from 2.5 km around, drivers from everywhere.
    fn call_fans(&mut self, players: &mut [Player]) {
        let mut able: Vec<usize> = (0..players.len())
            .filter(|&i| match players[i].kind {
                Kind::Still | Kind::Pedestrian => {
                    distance(players[i].at, self.map.square) < 2_500.0
                }
                Kind::Car => true,
                _ => false,
            })
            .collect();
        for _ in 0..CONCERT_FANS {
            let fan = &mut players[able.swap_remove(self.random.below(able.len()))];
            fan.fan = true;
            fan.pace = self.random.between(1.6, 2.6);
            fan.wait = self.random.between(0.0, 60.0);
            if fan.kind == Kind::Car {
                fan.route = Route::Follow(self.destinations.square);
                fan.pace = fan.pace.min(1.3);
            }
        }
    }

    fn advance(&mut self, player: &mut Player) {
        if let Route::Fly(flight) = player.route {
            player.route = Route::Fly(self.fly(player, flight));
            return;
        }
        if let Some(fighter) = player.fighter {
            self.follow_war(player, fighter);
        }
        if player.wait > 0.0 {
            player.wait -= STEP;
            return;
        }
        if let Some(fighter) = player.fighter.filter(|f| f.fighting) {
            self.fight(player, fighter);
            return;
        }
        if let Route::Crowd(spot) = player.route {
            let gap = distance(player.at, spot);
            if gap < 1.0 {
                player.wait = self.random.between(5.0, 40.0);
                player.route = Route::Crowd(self.spot());
            } else {
                let stride = (1.4 * STEP).min(gap);
                player.at.0 += (spot.0 - player.at.0) / gap * stride;
                player.at.1 += (spot.1 - player.at.1) / gap * stride;
            }
            return;
        }
        let network = self.network(player.kind);
        let mut budget = STEP;
        while budget > 0.0 {
            if player.edge == u32::MAX {
                match self.next_edge(player) {
                    Some(edge) => player.edge = edge,
                    None => {
                        self.arrive(player);
                        return;
                    }
                }
            }
            let edge = network.edges[player.edge as usize];
            let speed = match player.kind {
                Kind::Still | Kind::Pedestrian => 1.4 * player.pace,
                Kind::Runner => 3.4 * player.pace,
                Kind::Car => edge.limit * player.pace,
                Kind::Motorbike if edge.motorway => 55.5,
                _ => edge.limit * player.pace,
            };
            let left = edge.length - player.done;
            if speed * budget < left {
                player.done += speed * budget;
                budget = 0.0;
            } else {
                budget -= left / speed;
                player.node = edge.to;
                player.edge = u32::MAX;
                player.done = 0.0;
            }
        }
        player.at = network.nodes[player.node as usize];
        if player.edge != u32::MAX {
            let edge = network.edges[player.edge as usize];
            let to = network.nodes[edge.to as usize];
            let ratio = player.done / edge.length;
            player.at = (
                player.at.0 + (to.0 - player.at.0) * ratio,
                player.at.1 + (to.1 - player.at.1) * ratio,
            );
        }
    }

    /// Sends a player on when the war has moved. A player on foot first runs back to the car.
    fn follow_war(&mut self, player: &mut Player, mut fighter: Fighter) {
        let place = self.wars[fighter.war].place;
        if fighter.place == place {
            return;
        }
        if fighter.fighting {
            let car = self.map.drive.nodes[player.node as usize];
            player.route = Route::Crowd(car);
            player.wait = 0.0;
            if distance(player.at, car) >= 1.0 {
                return;
            }
        }
        fighter.fighting = false;
        fighter.place = place;
        player.fighter = Some(fighter);
        player.route = Route::Follow(place);
    }

    fn fight(&mut self, player: &mut Player, fighter: Fighter) {
        let Route::Crowd(spot) = player.route else {
            unreachable!("fighters on site move from spot to spot")
        };
        let gap = distance(player.at, spot);
        if gap >= 1.0 {
            let stride = (3.0 * STEP).min(gap);
            player.at.0 += (spot.0 - player.at.0) / gap * stride;
            player.at.1 += (spot.1 - player.at.1) / gap * stride;
        } else if self.wars[fighter.war].place == fighter.place {
            player.wait = self.random.between(2.0, 10.0);
            player.route = Route::Crowd(self.cover(fighter));
        }
    }

    /// A spot on the gang's own side of the fight.
    fn cover(&mut self, fighter: Fighter) -> Point {
        let place = self.place(fighter.place);
        let angle = fighter.war as f32;
        (
            place.0 + angle.cos() * 35.0 * fighter.side + self.random.bell() * 25.0,
            place.1 + angle.sin() * 35.0 * fighter.side + self.random.bell() * 25.0,
        )
    }

    fn next_edge(&self, player: &mut Player) -> Option<u32> {
        if player.fan && player.kind != Kind::Car {
            return self.destinations.walk_to_square.next(player.node);
        }
        match &mut player.route {
            Route::Walk(path) => path.pop(),
            Route::Follow(tree) => self.destinations.trees[*tree].next(player.node),
            _ => None,
        }
    }

    fn spot(&mut self) -> Point {
        (
            self.map.square.0 + self.random.bell() * 60.0,
            self.map.square.1 + self.random.bell() * 60.0,
        )
    }

    fn arrive(&mut self, player: &mut Player) {
        if let Some(fighter) = &mut player.fighter {
            fighter.fighting = true;
            player.route = Route::Crowd(self.cover(*fighter));
            return;
        }
        let at_square = match player.route {
            Route::Follow(tree) => tree == self.destinations.square,
            _ => player.kind != Kind::Car,
        };
        if player.fan && at_square {
            player.route = Route::Crowd(self.spot());
            return;
        }
        match player.kind {
            Kind::Still => player.wait = f32::INFINITY,
            Kind::Pedestrian => {
                let angle = self.random.between(0.0, std::f32::consts::TAU);
                let reach = self.random.between(150.0, 900.0);
                let from = self.map.walk.nodes[player.node as usize];
                let goal = self
                    .map
                    .walk
                    .nearest((from.0 + angle.cos() * reach, from.1 + angle.sin() * reach));
                player.route =
                    Route::Walk(self.map.walk.walk(player.node, goal).unwrap_or_default());
                player.wait = self.random.between(1.0, 15.0);
            }
            Kind::Car => {
                let to_center = match self.scenario {
                    Scenario::RushHour if RUSH.contains(&self.time) => 0.75,
                    _ => 0.25,
                };
                let choices = if self.random.unit() < to_center {
                    self.destinations.center.clone()
                } else {
                    self.destinations.anywhere.clone()
                };
                player.route = Route::Follow(choices.start + self.random.below(choices.len()));
                player.wait = self.random.between(3.0, 30.0);
            }
            Kind::Runner | Kind::Motorbike => {
                player.route =
                    Route::Follow(self.destinations.motorway[player.toward_east as usize]);
                player.toward_east = !player.toward_east;
                player.wait = if player.convoy {
                    10.0
                } else {
                    self.random.between(0.0, 10.0)
                };
            }
            Kind::Plane => unreachable!("planes never leave Route::Fly"),
        }
    }

    fn fly(&mut self, plane: &mut Player, flight: Flight) -> Flight {
        let [start, end] = self.map.runway;
        let length = distance(start, end);
        let along = ((end.0 - start.0) / length, (end.1 - start.1) / length);
        let gate = (start.0 - along.0 * 7_000.0, start.1 - along.1 * 7_000.0);
        let mut next = flight;
        match flight {
            Flight::Cruise { goal, left } => {
                plane.heading = turn(plane.heading, plane.at, goal, 0.09 * STEP);
                plane.speed = approach(plane.speed, CRUISE_SPEED, 4.0 * STEP);
                plane.altitude = approach(plane.altitude, CRUISE_ALTITUDE, 12.0 * STEP);
                if distance(plane.at, goal) < 3_000.0 {
                    next = match left {
                        0 => Flight::Approach,
                        _ => Flight::Cruise {
                            goal: self.waypoint(),
                            left: left - 1,
                        },
                    };
                }
            }
            Flight::Approach => {
                plane.heading = turn(plane.heading, plane.at, gate, 0.15 * STEP);
                plane.speed = approach(plane.speed, 100.0, 4.0 * STEP);
                plane.altitude = approach(plane.altitude, 450.0, 10.0 * STEP);
                if distance(plane.at, gate) < 1_200.0 {
                    next = Flight::Final;
                }
            }
            Flight::Final => {
                plane.heading = turn(plane.heading, plane.at, start, 0.2 * STEP);
                plane.speed = approach(plane.speed, 75.0, 2.0 * STEP);
                let glide = distance(plane.at, start) * 0.065;
                plane.altitude = approach(plane.altitude, glide.min(plane.altitude), 10.0 * STEP);
                if distance(plane.at, start) < 150.0 {
                    plane.altitude = 0.0;
                    next = Flight::Roll;
                }
            }
            Flight::Roll => {
                plane.heading = turn(plane.heading, plane.at, end, 0.5 * STEP);
                plane.speed = approach(plane.speed, 0.0, 2.0 * STEP);
                if plane.speed == 0.0 {
                    plane.wait = self.random.between(15.0, 45.0);
                    next = Flight::Parked;
                }
            }
            Flight::Parked => {
                plane.wait -= STEP;
                if plane.wait <= 0.0 {
                    plane.at = start;
                    plane.heading = along.1.atan2(along.0);
                    next = Flight::TakeOff;
                }
            }
            Flight::TakeOff => {
                plane.speed = approach(plane.speed, 90.0, 3.0 * STEP);
                if plane.speed >= 90.0 {
                    next = Flight::Cruise {
                        goal: self.waypoint(),
                        left: 7,
                    };
                }
            }
        }
        plane.at.0 += plane.heading.cos() * plane.speed * STEP;
        plane.at.1 += plane.heading.sin() * plane.speed * STEP;
        next
    }
}
