//! The simulated players: loners, pairs, cars with a crew, chases, small gang wars, a few planes.

use std::collections::VecDeque;

use crate::map::{EAST, Map, NORTH, Network, Point, SOUTH, Tree, WEST, distance};
use crate::random::Random;

pub const PLAYERS: usize = 10_000;
pub const STEP: f32 = 0.1;
/// The group of a player who interacts with nobody.
pub const ALONE: u32 = u32::MAX;

/// What a player is doing. It only picks the color in the video.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Role {
    Idle,
    Walk,
    Drive,
    Ride,
    Fly,
    Fugitive,
    Hunter,
    GangA,
    GangB,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mood {
    /// 100 pairs of gangs, of which about 20 shoot at any moment, and 30 chases.
    Calm,
    /// 400 pairs of gangs, of which about 80 shoot at any moment, and 100 chases.
    Wild,
}

pub const MOODS: [Mood; 2] = [Mood::Calm, Mood::Wild];

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Stand,
    Walk,
    Drive,
    /// Drives where `run_war` sends it, then waits.
    Gang,
    Ride,
    /// Along the whole motorway, back and forth.
    Motorway,
    Fly,
}

enum Route {
    Stay,
    Walk(Vec<u32>),
    Follow(usize),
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

/// Something that moves on its own: one walker who leads friends, one vehicle, one plane.
struct Mover {
    way: Way,
    at: Point,
    altitude: f32,
    heading: f32,
    speed: f32,
    pace: f32,
    home: Point,
    node: u32,
    edge: u32,
    done: f32,
    wait: f32,
    route: Route,
    toward_east: bool,
}

pub struct Player {
    pub role: Role,
    pub at: Point,
    pub altitude: f32,
    /// Players of one group interact, so a border must not run between them.
    pub group: u32,
    offset: Point,
}

/// Players who follow the same mover: walkers side by side, or vehicles one behind another.
struct Convoy {
    first: usize,
    mover: usize,
    /// Seconds each player travels behind the leader.
    delays: Vec<f32>,
    trail: VecDeque<(Point, f32)>,
}

struct Chase {
    active: bool,
    until: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Driving,
    Fighting,
    Returning,
}

struct Fighter {
    spot: Point,
    wait: f32,
}

struct Gang {
    first: usize,
    mover: usize,
    fighters: Vec<Fighter>,
    stage: Stage,
}

struct War {
    place: usize,
    /// Halfway between the two buildings the gangs shoot from.
    site: Point,
    angle: f32,
    /// Unknown until both gangs are there.
    ends: f32,
    gangs: [Gang; 2],
}

enum Party {
    Friends(Convoy),
    Chase(Convoy, Chase),
    War(War),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Link {
    Companions,
    Chase,
    Shot,
}

impl Convoy {
    fn new(first: usize, mover: usize, delays: Vec<f32>) -> Self {
        Self {
            first,
            mover,
            delays,
            trail: VecDeque::new(),
        }
    }
}

/// Destinations that many players share, computed once for all runs.
pub struct Destinations {
    trees: Vec<Tree>,
    spots: usize,
}

const SPREAD_SPOTS: usize = 160;
const TOWN_SPOTS: usize = 40;

impl Destinations {
    pub fn new(map: &Map) -> Self {
        let mut random = Random(7);
        let mut goals: Vec<u32> = (0..SPREAD_SPOTS)
            .map(|_| map.drive.nearest(map.homes[random.below(map.homes.len())]))
            .collect();
        goals.extend((0..TOWN_SPOTS).map(|_| {
            map.drive
                .nearest((random.bell() * 900.0, random.bell() * 900.0))
        }));
        goals.extend(map.drive.motorway_ends());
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
            spots: SPREAD_SPOTS + TOWN_SPOTS,
        }
    }
}

pub struct World<'a> {
    map: &'a Map,
    destinations: &'a Destinations,
    random: Random,
    /// Running total of how much each spot attracts, so that most of the map stays empty.
    pull: Vec<f32>,
    pub time: f32,
    pub players: Vec<Player>,
    movers: Vec<Mover>,
    parties: Vec<Party>,
    /// The party and the middle of each fight, from the first gang's arrival to the last one's leave.
    pub fights: Vec<(usize, Point)>,
    /// Pairs of players who interacted during the last second.
    pub links: Vec<(usize, usize, Link)>,
}

const RUN: f32 = 4.0;
const SHOOTS_WITHIN: f32 = 80.0;
const CRUISE_SPEED: f32 = 250.0;
const CRUISE_ALTITUDE: f32 = 900.0;

fn turn(heading: f32, at: Point, goal: Point, limit: f32) -> f32 {
    let wanted = (goal.1 - at.1).atan2(goal.0 - at.0);
    let gap = (wanted - heading + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU);
    heading + (gap - std::f32::consts::PI).clamp(-limit, limit)
}

fn approach(value: f32, goal: f32, step: f32) -> f32 {
    value + (goal - value).clamp(-step, step)
}

fn toward(at: Point, goal: Point, stride: f32) -> Point {
    let gap = distance(at, goal);
    if gap <= stride {
        return goal;
    }
    (
        at.0 + (goal.0 - at.0) / gap * stride,
        at.1 + (goal.1 - at.1) / gap * stride,
    )
}

/// Share of the players outside chases and fights who live that way. The rest drives.
const CROWD: [(Way, f32); 6] = [
    (Way::Fly, 0.01),
    (Way::Motorway, 0.03),
    (Way::Ride, 0.05),
    (Way::Stand, 0.2),
    (Way::Walk, 0.36),
    (Way::Drive, 1.0),
];

impl<'a> World<'a> {
    /// `large` is the number of players in the first fight, 0 for a usual one.
    pub fn new(
        map: &'a Map,
        destinations: &'a Destinations,
        mood: Mood,
        seed: u64,
        large: usize,
    ) -> Self {
        let mut world = Self {
            map,
            destinations,
            random: Random(seed),
            pull: Vec::new(),
            time: 0.0,
            players: Vec::with_capacity(PLAYERS),
            movers: Vec::new(),
            parties: Vec::new(),
            fights: Vec::new(),
            links: Vec::new(),
        };
        let mut total = 0.0;
        for _ in 0..destinations.spots {
            total += (1.2 * world.random.bell()).exp();
            world.pull.push(total);
        }
        let (wars, chases) = match mood {
            Mood::Calm => (100, 30),
            Mood::Wild => (400, 100),
        };
        (0..wars).for_each(|i| world.add_war(if i == 0 { large } else { 0 }));
        (0..chases).for_each(|_| world.add_chase());
        let others = (PLAYERS - world.players.len()) as f32;
        for (way, share) in CROWD {
            let end = (world.players.len() + (others * share) as usize).min(PLAYERS);
            while world.players.len() < end {
                let count = world.headcount().min(end - world.players.len());
                world.add_friends(way, count);
            }
        }
        world.place_players();
        world
    }

    fn spot(&mut self) -> usize {
        let draw = self.random.unit() * self.pull[self.pull.len() - 1];
        self.pull
            .partition_point(|p| *p <= draw)
            .min(self.pull.len() - 1)
    }

    fn place(&self, tree: usize) -> Point {
        self.map.drive.nodes[self.destinations.trees[tree].target as usize]
    }

    fn around(&mut self, center: Point, reach: f32) -> Point {
        (
            center.0 + self.random.bell() * reach,
            center.1 + self.random.bell() * reach,
        )
    }

    /// Four players out of five live around a popular spot, the last one in any building.
    fn home(&mut self) -> Point {
        if self.random.unit() < 0.2 {
            return self.map.homes[self.random.below(self.map.homes.len())];
        }
        let spot = self.spot();
        self.around(self.place(spot), 180.0)
    }

    fn network(&self, way: Way) -> &'a Network {
        match way {
            Way::Stand | Way::Walk => &self.map.walk,
            _ => &self.map.drive,
        }
    }

    fn add_mover(&mut self, way: Way, home: Point) -> usize {
        let node = match way {
            Way::Motorway => self.motorway_node(),
            _ => self.network(way).nearest(home),
        };
        let mut mover = Mover {
            way,
            at: self.network(way).nodes[node as usize],
            altitude: 0.0,
            heading: self.random.between(-3.1, 3.1),
            speed: 0.0,
            pace: self.random.between(0.8, 1.3),
            home,
            node,
            edge: u32::MAX,
            done: 0.0,
            wait: self.random.between(0.0, 20.0),
            route: Route::Stay,
            toward_east: self.random.unit() < 0.5,
        };
        if way == Way::Fly {
            mover.at = self.waypoint();
            mover.speed = CRUISE_SPEED;
            mover.altitude = CRUISE_ALTITUDE;
            let (goal, left) = (self.waypoint(), self.random.below(8) as u8);
            mover.route = Route::Fly(Flight::Cruise { goal, left });
        }
        self.movers.push(mover);
        self.movers.len() - 1
    }

    fn motorway_node(&mut self) -> u32 {
        let [west, east] = [0, 1].map(|i| &self.destinations.trees[self.destinations.spots + i]);
        let mut path = vec![west.target];
        while let Some(edge) = east.next(path[path.len() - 1]) {
            path.push(self.map.drive.edges[edge as usize].to);
        }
        path[self.random.below(path.len())]
    }

    fn add_players(&mut self, role: Role, count: usize, spread: f32) -> usize {
        let first = self.players.len();
        for _ in 0..count {
            let offset = self.around((0.0, 0.0), spread);
            self.players.push(Player {
                role,
                at: (0.0, 0.0),
                altitude: 0.0,
                group: ALONE,
                offset,
            });
        }
        first
    }

    /// A bell curve around 1.5: as many of 1 as of 2, then a fast drop. Then 2% of 7 to 12.
    fn headcount(&mut self) -> usize {
        if self.random.unit() < 0.02 {
            return 7 + self.random.below(6);
        }
        loop {
            let size = (1.5 + 1.5 * self.random.bell()).round();
            if size >= 1.0 {
                return size as usize;
            }
        }
    }

    fn add_friends(&mut self, way: Way, count: usize) {
        // Role, meters between friends, seats per vehicle.
        let (role, spread, seats) = match way {
            Way::Stand => (Role::Idle, 1.5, count),
            Way::Walk => (Role::Walk, 1.5, count),
            Way::Drive | Way::Gang => (Role::Drive, 0.7, 4),
            Way::Ride | Way::Motorway => (Role::Ride, 0.3, 2),
            Way::Fly => (Role::Fly, 0.7, count),
        };
        let first = self.add_players(role, count, spread);
        let home = self.home();
        let mover = self.add_mover(way, home);
        let delays = (0..count).map(|i| (i / seats) as f32 * 1.2).collect();
        self.parties
            .push(Party::Friends(Convoy::new(first, mover, delays)));
    }

    /// One or two fugitives in a car, and two or three cars of two hunters behind them.
    fn add_chase(&mut self) {
        let crew = 1 + self.random.below(2);
        let first = self.add_players(Role::Fugitive, crew, 0.7);
        let mut delays = vec![0.0; crew];
        for car in 0..2 + self.random.below(2) {
            self.add_players(Role::Hunter, 2, 0.7);
            let delay = 1.5 + car as f32 * 1.2 + self.random.unit();
            delays.extend([delay; 2]);
        }
        let home = self.home();
        let mover = self.add_mover(Way::Drive, home);
        self.movers[mover].pace = 1.7;
        let until = self.random.between(60.0, 180.0);
        let chase = Chase {
            active: true,
            until,
        };
        self.parties
            .push(Party::Chase(Convoy::new(first, mover, delays), chase));
    }

    /// Two sides, who drive to the same place and shoot from two buildings.
    fn add_war(&mut self, large: usize) {
        let place = self.spot();
        let size = self.headcount();
        // One fight in four is uneven by one.
        let other = size + (self.random.unit() < 0.25) as usize;
        let (size, other) = match large {
            0 => (size, other),
            _ => (large / 2, large - large / 2),
        };
        let gangs = [(Role::GangA, size), (Role::GangB, other)].map(|(role, count)| {
            let first = self.add_players(role, count, 2.0);
            let start = self.around(self.place(place), 400.0);
            let mover = self.add_mover(Way::Gang, start);
            self.movers[mover].route = Route::Follow(place);
            let fighters = (0..count)
                .map(|_| Fighter {
                    spot: start,
                    wait: 0.0,
                })
                .collect();
            Gang {
                first,
                mover,
                fighters,
                stage: Stage::Driving,
            }
        });
        let war = War {
            place,
            site: self.building_near(place),
            angle: self.random.between(0.0, std::f32::consts::TAU),
            ends: f32::INFINITY,
            gangs,
        };
        self.parties.push(Party::War(war));
    }

    fn building_near(&mut self, place: usize) -> Point {
        let wanted = self.around(self.place(place), 120.0);
        let homes = &self.map.homes;
        *homes
            .iter()
            .min_by(|a, b| distance(**a, wanted).total_cmp(&distance(**b, wanted)))
            .expect("the map has buildings")
    }

    /// One of the eight closest spots.
    fn next_battle(&mut self, last: usize) -> usize {
        let gap = |tree: &usize| distance(self.place(last), self.place(*tree));
        let mut places: Vec<usize> = (0..self.destinations.spots)
            .filter(|t| gap(t) > 300.0)
            .collect();
        places.sort_by(|a, b| gap(a).total_cmp(&gap(b)));
        places[self.random.below(8)]
    }

    fn waypoint(&mut self) -> Point {
        let margin = 2_000.0;
        let x = self.random.between(WEST + margin, EAST - margin);
        (x, self.random.between(SOUTH + margin, NORTH - margin))
    }

    pub fn step(&mut self) {
        self.time += STEP;
        let mut movers = std::mem::take(&mut self.movers);
        movers.iter_mut().for_each(|m| self.advance(m));
        self.movers = movers;
        self.place_players();
    }

    fn place_players(&mut self) {
        let mut parties = std::mem::take(&mut self.parties);
        for (index, party) in parties.iter_mut().enumerate() {
            // Three numbers per party: everyone together, then each gang on its own.
            let group = 3 * index as u32;
            match party {
                Party::Friends(convoy) => {
                    let group = if convoy.delays.len() > 1 {
                        group
                    } else {
                        ALONE
                    };
                    self.follow(convoy, group);
                }
                Party::Chase(convoy, chase) => {
                    if self.time >= chase.until {
                        // A caught fugitive rests, then flees again.
                        chase.active = !chase.active;
                        let lasts = if chase.active {
                            (60.0, 180.0)
                        } else {
                            (20.0, 40.0)
                        };
                        chase.until = self.time + self.random.between(lasts.0, lasts.1);
                    }
                    if !chase.active {
                        self.movers[convoy.mover].wait = 2.0 * STEP;
                    }
                    self.follow(convoy, group);
                }
                Party::War(war) => self.run_war(war, group),
            }
        }
        self.fights.clear();
        for (index, party) in parties.iter().enumerate() {
            if let Party::War(war) = party
                && war.gangs.iter().any(|g| g.stage != Stage::Driving)
            {
                self.fights.push((index, war.site));
            }
        }
        self.parties = parties;
    }

    fn seat(&mut self, first: usize, count: usize, mover: usize, group: u32) {
        let mover = &self.movers[mover];
        for player in &mut self.players[first..first + count] {
            player.at = (mover.at.0 + player.offset.0, mover.at.1 + player.offset.1);
            player.altitude = mover.altitude;
            player.group = group;
        }
    }

    /// Everyone is where the leader was some seconds ago.
    fn follow(&mut self, convoy: &mut Convoy, group: u32) {
        let mover = &self.movers[convoy.mover];
        convoy.trail.push_front((mover.at, mover.altitude));
        let longest = convoy.delays.iter().fold(0.0f32, |a, b| a.max(*b));
        convoy.trail.truncate((longest / STEP) as usize + 1);
        for (player, delay) in self.players[convoy.first..].iter_mut().zip(&convoy.delays) {
            let back = ((delay / STEP) as usize).min(convoy.trail.len() - 1);
            let (at, altitude) = convoy.trail[back];
            player.at = (at.0 + player.offset.0, at.1 + player.offset.1);
            player.altitude = altitude;
            player.group = group;
        }
    }

    fn run_war(&mut self, war: &mut War, group: u32) {
        let over = self.time >= war.ends;
        for side in 0..2 {
            let mut stage = war.gangs[side].stage;
            let car = self.movers[war.gangs[side].mover].at;
            let arrived = matches!(self.movers[war.gangs[side].mover].route, Route::Stay);
            if stage == Stage::Driving && arrived && !over {
                stage = Stage::Fighting;
                for i in 0..war.gangs[side].fighters.len() {
                    war.gangs[side].fighters[i] = Fighter {
                        spot: self.cover(war, side),
                        wait: 0.0,
                    };
                }
            }
            if stage == Stage::Fighting && over {
                stage = Stage::Returning;
            }
            war.gangs[side].stage = stage;
            if stage == Stage::Driving {
                let gang = &war.gangs[side];
                self.seat(
                    gang.first,
                    gang.fighters.len(),
                    gang.mover,
                    group + 1 + side as u32,
                );
                continue;
            }
            for i in 0..war.gangs[side].fighters.len() {
                let index = war.gangs[side].first + i;
                let fighter = &mut war.gangs[side].fighters[i];
                let goal = if stage == Stage::Returning {
                    car
                } else {
                    fighter.spot
                };
                self.players[index].at = toward(self.players[index].at, goal, RUN * STEP);
                self.players[index].group = group;
                if stage == Stage::Fighting && self.players[index].at == goal {
                    fighter.wait -= STEP;
                    if fighter.wait <= 0.0 {
                        let wait = self.random.between(3.0, 12.0);
                        war.gangs[side].fighters[i] = Fighter {
                            spot: self.cover(war, side),
                            wait,
                        };
                    }
                }
            }
        }
        if war.ends == f32::INFINITY && war.gangs.iter().all(|g| g.stage == Stage::Fighting) {
            // A duel lasts about one minute, a large fight up to five.
            let size = war.gangs[0].fighters.len() as f32;
            war.ends = self.time + self.random.between(40.0, 80.0) + (15.0 * size).min(220.0);
        }
        let back = |gang: &Gang| {
            let car = self.movers[gang.mover].at;
            let mut fighters = self.players[gang.first..].iter().take(gang.fighters.len());
            gang.stage == Stage::Driving || fighters.all(|p| distance(p.at, car) < 1.0)
        };
        if over && war.gangs.iter().all(back) {
            war.place = self.next_battle(war.place);
            war.site = self.building_near(war.place);
            war.angle = self.random.between(0.0, std::f32::consts::TAU);
            war.ends = f32::INFINITY;
            for gang in &mut war.gangs {
                gang.stage = Stage::Driving;
                self.movers[gang.mover].route = Route::Follow(war.place);
            }
        }
    }

    /// A spot in the gang's own building, 30 m from the middle.
    fn cover(&mut self, war: &War, side: usize) -> Point {
        let reach = if side == 0 { -30.0 } else { 30.0 };
        let building = (
            war.site.0 + war.angle.cos() * reach,
            war.site.1 + war.angle.sin() * reach,
        );
        self.around(building, 7.0)
    }

    /// Lists who interacted with whom. Runs once per simulated second.
    pub fn interact(&mut self) {
        self.links.clear();
        for party in &self.parties {
            match party {
                Party::Friends(convoy) => {
                    let first = convoy.first;
                    let friends = first + 1..first + convoy.delays.len();
                    self.links
                        .extend(friends.map(|i| (first, i, Link::Companions)));
                }
                Party::Chase(convoy, chase) => {
                    let first = convoy.first;
                    let hunters = (first..)
                        .zip(&convoy.delays)
                        .filter(|(_, d)| **d > 0.0 && chase.active);
                    self.links
                        .extend(hunters.map(|(i, _)| (first, i, Link::Chase)));
                }
                Party::War(war) => {
                    let ready = [0, 1].map(|side| {
                        let gang = &war.gangs[side];
                        let fighters = gang.first..gang.first + gang.fighters.len();
                        let close =
                            |i: &usize| distance(self.players[*i].at, war.site) < SHOOTS_WITHIN;
                        let fights = gang.stage == Stage::Fighting;
                        fighters.filter(|i| fights && close(i)).collect::<Vec<_>>()
                    });
                    for (own, other) in [(&ready[0], &ready[1]), (&ready[1], &ready[0])] {
                        for &shooter in own.iter().filter(|_| !other.is_empty()) {
                            let target = other[self.random.below(other.len())];
                            self.links.push((shooter, target, Link::Shot));
                        }
                    }
                }
            }
        }
    }

    fn advance(&mut self, mover: &mut Mover) {
        if let Route::Fly(flight) = mover.route {
            mover.route = Route::Fly(self.fly(mover, flight));
            return;
        }
        if mover.wait > 0.0 {
            mover.wait -= STEP;
            return;
        }
        let network = self.network(mover.way);
        let mut budget = STEP;
        while budget > 0.0 {
            if mover.edge == u32::MAX {
                let next = match &mut mover.route {
                    Route::Walk(path) => path.pop(),
                    Route::Follow(tree) => self.destinations.trees[*tree].next(mover.node),
                    _ => None,
                };
                let Some(edge) = next else {
                    self.arrive(mover);
                    break;
                };
                mover.edge = edge;
            }
            let edge = network.edges[mover.edge as usize];
            let speed = match mover.way {
                Way::Stand | Way::Walk => 1.4 * mover.pace,
                Way::Motorway if edge.motorway => 55.5,
                _ => (edge.limit * mover.pace).min(55.5),
            };
            let left = edge.length - mover.done;
            if speed * budget < left {
                mover.done += speed * budget;
                budget = 0.0;
            } else {
                budget -= left / speed;
                mover.node = edge.to;
                mover.edge = u32::MAX;
                mover.done = 0.0;
            }
        }
        mover.at = network.nodes[mover.node as usize];
        if mover.edge != u32::MAX {
            let edge = network.edges[mover.edge as usize];
            mover.at = toward(mover.at, network.nodes[edge.to as usize], mover.done);
        }
    }

    fn arrive(&mut self, mover: &mut Mover) {
        match mover.way {
            Way::Stand => mover.wait = f32::INFINITY,
            Way::Walk => {
                let goal = self.around(mover.home, 300.0);
                let goal = self.map.walk.nearest(goal);
                let path = self.map.walk.walk(mover.node, goal);
                mover.route = Route::Walk(path.unwrap_or_default());
                mover.wait = self.random.between(2.0, 60.0);
            }
            Way::Gang => mover.route = Route::Stay,
            Way::Drive | Way::Ride => {
                mover.route = Route::Follow(self.spot());
                mover.wait = self.random.between(5.0, 60.0);
            }
            Way::Motorway => {
                mover.route = Route::Follow(self.destinations.spots + mover.toward_east as usize);
                mover.toward_east = !mover.toward_east;
                mover.wait = self.random.between(0.0, 10.0);
            }
            Way::Fly => unreachable!("planes never leave Route::Fly"),
        }
    }

    fn fly(&mut self, plane: &mut Mover, flight: Flight) -> Flight {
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
