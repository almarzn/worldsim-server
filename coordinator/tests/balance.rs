//! A coordinator with zones that only say who is on their ground. What happens to the entities when a map changes is
//! played by `zone-server/tests/crossing.rs`.
#![expect(clippy::expect_used, reason = "a test")]

use std::{collections::BTreeMap, time::Duration};

use worldsim_bus::{Faults, MemoryNetwork, MemoryZoneBus, Passing, Place, ZoneBus};
use worldsim_coordinator::{Coordinator, Limits, News, cost_of};
use worldsim_core::{Vec3, ZoneId};
use worldsim_snapshots::{MemorySnapshots, MemoryStore};
use worldsim_world_messages::Timestamp;
use worldsim_zone_messages::{Load, WorldMap};
use worldsim_zones::{CellMap, ZoneLayout};

const STEP: Duration = Duration::from_millis(100);
/// A load can be lost, and come twice or late.
const FAULTS: Faults = Faults {
    lost: 10,
    repeated: 10,
    longest_delay: 3,
};
const CHARACTERS: u32 = 300;
/// The world is 40 cells wide and as many high. Its middle is at 0.
const SIDE: usize = 40;

type Program = Coordinator<MemoryZoneBus, MemoryStore>;

struct Game {
    now: Duration,
    bus: MemoryNetwork,
    store: MemorySnapshots,
    zones: BTreeMap<ZoneId, MemoryZoneBus>,
    coordinators: Vec<Program>,
    players: Vec<Vec3>,
    characters: Vec<Vec3>,
    /// When each map was drawn.
    maps: Vec<Duration>,
}

impl Game {
    /// Four zones in a grid, then those without any ground. All of them have a server.
    fn new(zones: u32) -> Self {
        let bus = MemoryNetwork::new(1, FAULTS, Timestamp(0));
        let edge = -2000.0;
        let owner =
            |column, row| ZoneId(u32::from(column >= SIDE / 2) + 2 * u32::from(row >= SIDE / 2));
        let cells = CellMap::new((edge, edge), (SIDE, SIDE), zones, owner).expect("a map");
        let of_grid = |zone: ZoneId| if zone.0 < 4 { CHARACTERS / 4 } else { 0 };
        let map = WorldMap::new(cells, of_grid);
        let store = MemorySnapshots::default();
        store.store().draw_first(&map.encode());
        let all = map.cells.zones();
        let mut game = Self {
            now: Duration::ZERO,
            zones: all
                .map(|zone| (zone, bus.zone(Place::Zone(zone))))
                .collect(),
            bus,
            store,
            coordinators: Vec::new(),
            players: Vec::new(),
            characters: crowd(CHARACTERS, (0.0, 0.0), 1900.0),
            maps: Vec::new(),
        };
        game.add_coordinator();
        game
    }

    fn add_coordinator(&mut self) {
        let bus = self.bus.zone(Place::Coordinator);
        let coordinator = Coordinator::new(bus, self.store.store(), Limits::default());
        self.coordinators.push(coordinator);
    }

    /// The last map. The test takes it as the one that counts at once.
    fn map(&self) -> WorldMap {
        let map = self.store.drawn().expect("a map").map;
        WorldMap::decode(&map).expect("a map that it can read")
    }

    fn load(&self, map: &WorldMap, zone: ZoneId) -> Load {
        let here = |all: &[Vec3]| -> Vec<Vec3> {
            let all = all.iter().copied();
            all.filter(|&at| map.cells.owner(at) == zone).collect()
        };
        let (players, characters) = (here(&self.players), here(&self.characters));
        Load::new(0, &map.cells, players.into_iter(), characters.into_iter())
    }

    fn costs(&self) -> Vec<f32> {
        let map = self.map();
        let zones = map.cells.zones();
        zones.map(|zone| cost_of(&self.load(&map, zone))).collect()
    }

    fn run(&mut self, seconds: u64) {
        let end = self.now + Duration::from_secs(seconds);
        while self.now < end {
            self.now += STEP;
            if self.now.subsec_millis() == 0 {
                let map = self.map();
                let loads: Vec<_> = self
                    .zones
                    .keys()
                    .map(|&zone| (zone, self.load(&map, zone)))
                    .collect();
                for (zone, load) in loads {
                    let payload = load.encode();
                    let bus = self.zones.get_mut(&zone).expect("a zone");
                    bus.send(Passing::Load { zone, payload })
                        .expect("it is small");
                }
            }
            self.bus.advance(Timestamp(
                u64::try_from(self.now.as_millis()).unwrap_or(u64::MAX),
            ));
            self.store.advance(self.now);
            for coordinator in &mut self.coordinators {
                if coordinator.step(self.now) == Some(News::Drew) {
                    self.maps.push(self.now);
                }
            }
        }
    }

    fn cells(&self, zone: ZoneId) -> usize {
        let map = self.map();
        let all = 0..map.cells.len();
        all.filter(|&cell| map.cells.owner_of(cell) == Some(zone))
            .count()
    }
}

/// People in a disk, always the same ones.
fn crowd(count: u32, (x, y): (f32, f32), radius: f32) -> Vec<Vec3> {
    let place = |number: u32| {
        let part = f64::from(number) / f64::from(count);
        let angle = f64::from(number) * 2.399_963;
        let away = f64::from(radius) * part.sqrt();
        #[expect(clippy::cast_possible_truncation, reason = "a few kilometers")]
        let at = |center: f32, share: f64| center + (away * share) as f32;
        Vec3::new(at(x, angle.cos()), at(y, angle.sin()), 0.0)
    };
    (0..count).map(place).collect()
}

fn busiest(costs: &[f32]) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "a few zones")]
    let share = costs.iter().sum::<f32>() / costs.len() as f32;
    costs.iter().copied().fold(0.0, f32::max) / share
}

#[test]
fn a_dense_center_is_shared_and_the_country_is_not() {
    let mut game = Game::new(4);
    // The center is in the ground of zone 3, and nearly everybody is there.
    game.players = crowd(2000, (900.0, 900.0), 500.0);
    game.players.extend(crowd(100, (0.0, 0.0), 1900.0));
    assert!(busiest(&game.costs()) > 3.0);
    game.run(400);
    let costs = game.costs();
    assert!(busiest(&costs) < 1.3, "{costs:?}");
    let cells: Vec<usize> = game
        .map()
        .cells
        .zones()
        .map(|zone| game.cells(zone))
        .collect();
    // The one that had the center gave a part of it away. The country stays with whoever had it.
    assert!((1..400).contains(&cells[3]), "{cells:?}");
    assert!(cells[..3].iter().all(|&cells| cells > 390), "{cells:?}");
    // It then leaves them alone.
    let maps = game.maps.len();
    game.run(300);
    assert_eq!(game.maps.len(), maps);
    let map = game.map();
    let characters: u32 = map.cells.zones().map(|zone| map.characters(zone)).sum();
    assert_eq!(characters, CHARACTERS);
}

#[test]
fn a_new_server_gets_ground() {
    let mut game = Game::new(6);
    game.players = crowd(3000, (0.0, 0.0), 800.0);
    game.zones.remove(&ZoneId(5));
    assert_eq!(game.cells(ZoneId(4)), 0);
    game.run(400);
    let costs = game.costs();
    assert!(busiest(&costs[..5]) < 1.3, "{costs:?}");
    assert_eq!(
        game.cells(ZoneId(5)),
        0,
        "a zone without a server got ground"
    );
}

#[test]
fn nothing_moves_without_a_reason() {
    let mut game = Game::new(4);
    // Uneven, but no server has much to do.
    game.players = crowd(200, (900.0, 900.0), 300.0);
    game.run(60);
    // Busy, but even.
    game.players = crowd(4000, (0.0, 0.0), 800.0);
    game.run(60);
    // For a moment only.
    game.players = crowd(4000, (400.0, 400.0), 800.0);
    game.run(4);
    game.players = crowd(4000, (0.0, 0.0), 800.0);
    game.run(60);
    assert!(game.maps.is_empty(), "{:?}", game.maps);
}

#[test]
fn the_ground_of_a_zone_without_a_server_stays() {
    let mut game = Game::new(4);
    game.players = crowd(2000, (900.0, 900.0), 500.0);
    game.zones.remove(&ZoneId(1));
    let ground = |game: &Game| -> Vec<bool> {
        let map = game.map();
        let all = 0..map.cells.len();
        all.map(|cell| map.cells.owner_of(cell) == Some(ZoneId(1)))
            .collect()
    };
    let before = ground(&game);
    game.run(200);
    assert_ne!(game.maps, [Duration::ZERO; 0]);
    assert_eq!(ground(&game), before);
}

#[test]
fn another_coordinator_goes_on_when_one_dies() {
    // Dead just after its first map, or at any time around it.
    for after in (0..40).step_by(3) {
        let mut game = Game::new(4);
        game.players = crowd(2000, (900.0, 900.0), 500.0);
        game.add_coordinator();
        game.run(after);
        game.coordinators.remove(0);
        game.add_coordinator();
        game.run(400);
        let costs = game.costs();
        assert!(busiest(&costs) < 1.3, "dead after {after} s: {costs:?}");
        for two in game.maps.windows(2) {
            assert!(
                two[1] >= two[0] + Duration::from_secs(20),
                "{:?}",
                game.maps
            );
        }
    }
}

#[test]
fn a_crowd_that_cannot_be_shared_does_not_hold_up_the_others() {
    let mut game = Game::new(4);
    // All in one cell of zone 3, then a crowd of zone 0.
    game.players = crowd(1000, (950.0, 950.0), 30.0);
    game.players.extend(crowd(900, (-900.0, -900.0), 450.0));
    game.run(200);
    let costs = game.costs();
    assert!(costs[..3].iter().all(|&cost| cost < 550.0), "{costs:?}");
}

#[test]
fn a_very_full_cell_can_go_too() {
    let mut game = Game::new(4);
    game.players = crowd(600, (950.0, 950.0), 30.0);
    game.players.extend(crowd(600, (1250.0, 950.0), 30.0));
    game.run(200);
    let costs = game.costs();
    assert!(costs.iter().all(|&cost| cost < 700.0), "{costs:?}");
}

#[test]
fn a_zone_that_the_map_does_not_have_changes_nothing() {
    let mut game = Game::new(4);
    game.players = crowd(2000, (900.0, 900.0), 500.0);
    for zone in [4, 5].map(ZoneId) {
        game.zones.insert(zone, game.bus.zone(Place::Zone(zone)));
    }
    game.run(300);
    let costs = game.costs();
    assert!(busiest(&costs) < 1.3, "{costs:?}");
}
