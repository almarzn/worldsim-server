//! What every [`ZoneLayout`] promises. A new layout joins by adding a case to [`cases`].

use std::num::NonZeroU16;

use worldsim_core::{Vec3, ZoneId};
use worldsim_zones::{
    BAND, CellMap, FixedGrid, GridError, SHOWN, SingleZone, ZoneLayout, shown_to,
};

const SEED: u64 = 0x5eed;
const SAMPLES: usize = 20_000;

struct Case {
    name: &'static str,
    layout: Box<dyn ZoneLayout>,
    /// Every zone of the layout.
    zones: Vec<ZoneId>,
    /// Half the side of a square around the origin that reaches into every zone.
    reach: f32,
}

fn cases() -> Result<Vec<Case>, GridError> {
    Ok(vec![
        Case {
            name: "single zone",
            layout: Box::new(SingleZone),
            zones: vec![ZoneId(0)],
            reach: 5_000.0,
        },
        grid("grid of one", -300.0, -300.0, 600.0, 1, 1)?,
        grid("4 by 3 grid", -1_200.0, -900.0, 600.0, 4, 3)?,
        grid("row of 5", -1_500.0, -300.0, 600.0, 5, 1)?,
        grid("uneven grid", -1_234.5, -987.6, 701.3, 3, 4)?,
        cells(
            "cells in two halves",
            |column, _| usize::from(column >= 20),
            2,
        )?,
        cells(
            "a zone of one cell",
            |c, r| usize::from((c, r) == (20, 20)),
            2,
        )?,
        // Each one alone among others, as bad as it gets.
        cells("cells in disorder", |c, r| (c * 7 + r * 13) % 11, 11)?,
    ])
}

/// 40 by 40 cells around the origin.
fn cells(
    name: &'static str,
    owner: fn(usize, usize) -> usize,
    zones: u32,
) -> Result<Case, GridError> {
    let all: Vec<ZoneId> = (0..zones).map(ZoneId).collect();
    let map = CellMap::new((-2_000.0, -2_000.0), (40, 40), zones, |column, row| {
        all[owner(column, row)]
    });
    Ok(Case {
        name,
        layout: Box::new(map.ok_or(GridError::OutOfRange)?),
        zones: all,
        reach: 2_500.0,
    })
}

fn grid(
    name: &'static str,
    west: f32,
    south: f32,
    side: f32,
    columns: u16,
    rows: u16,
) -> Result<Case, GridError> {
    // Zero overflows, which fails the test.
    let count = |value: u16| NonZeroU16::MIN.saturating_add(value - 1);
    let layout = FixedGrid::new(west, south, side, count(columns), count(rows));
    Ok(Case {
        name,
        layout: Box::new(layout?),
        zones: (0..u32::from(columns) * u32::from(rows))
            .map(ZoneId)
            .collect(),
        reach: 3_000.0,
    })
}

/// `SplitMix64`: the same seed gives the same positions on every run.
struct Random(u64);

impl Random {
    /// A number in `-limit..limit`.
    fn coordinate(&mut self, limit: f32) -> f32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^= mixed >> 31;
        let unit = f32::from((mixed >> 48) as u16) / 65_536.0;
        limit * (2.0 * unit - 1.0)
    }

    fn position(&mut self, reach: f32) -> Vec3 {
        Vec3::new(
            self.coordinate(reach),
            self.coordinate(reach),
            self.coordinate(1_000.0),
        )
    }
}

/// Random positions, half of them snapped to multiples of 100 m so that some fall on lines.
fn positions(reach: f32) -> impl Iterator<Item = Vec3> {
    let mut random = Random(SEED);
    (0..SAMPLES).map(move |index| {
        let position = random.position(reach);
        if index % 2 == 0 {
            return position;
        }
        let snap = |value: f32| (value / 100.0).round() * 100.0;
        Vec3::new(snap(position.x), snap(position.y), position.z)
    })
}

#[test]
fn every_position_has_an_owner() -> Result<(), GridError> {
    let odd = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        f32::MIN,
        -0.0,
    ];
    for case in cases()? {
        let odd_positions = odd.iter().flat_map(|&a| {
            odd.iter()
                .flat_map(move |&b| [Vec3::new(a, b, 0.0), Vec3::new(0.0, a, b)])
        });
        for position in positions(case.reach).chain(odd_positions) {
            let owner = case.layout.owner(position);
            assert!(case.zones.contains(&owner), "{}: {position:?}", case.name);
            assert_eq!(
                case.layout.owner(position),
                owner,
                "{}: {position:?}",
                case.name
            );
        }
    }
    Ok(())
}

#[test]
fn every_zone_owns_a_position() -> Result<(), GridError> {
    for case in cases()? {
        let owners: Vec<ZoneId> = positions(case.reach)
            .map(|position| case.layout.owner(position))
            .collect();
        for zone in &case.zones {
            assert!(owners.contains(zone), "{}: {zone:?}", case.name);
        }
    }
    Ok(())
}

#[test]
fn neighbors_are_other_zones_in_ascending_order_and_symmetric() -> Result<(), GridError> {
    for case in cases()? {
        for &zone in &case.zones {
            let neighbors = case.layout.neighbors(zone);
            assert!(
                neighbors.is_sorted_by(|a, b| a < b),
                "{}: {zone:?} has {neighbors:?}",
                case.name
            );
            for neighbor in neighbors {
                assert_ne!(neighbor, zone, "{}", case.name);
                assert!(case.zones.contains(&neighbor), "{}", case.name);
                assert!(
                    case.layout.neighbors(neighbor).contains(&zone),
                    "{}: {neighbor:?} misses {zone:?}",
                    case.name
                );
            }
        }
    }
    Ok(())
}

/// A ghost goes only to a neighbor, so a neighbor must own whatever is within the band.
#[test]
fn positions_within_the_band_belong_to_the_zone_or_a_neighbor() -> Result<(), GridError> {
    for case in cases()? {
        let mut random = Random(SEED + 1);
        for from in positions(case.reach) {
            let (dx, dy) = (random.coordinate(BAND), random.coordinate(BAND));
            if dx.hypot(dy) > BAND {
                continue;
            }
            let to = Vec3::new(from.x + dx, from.y + dy, from.z);
            let (home, other) = (case.layout.owner(from), case.layout.owner(to));
            assert!(
                home == other || case.layout.neighbors(home).contains(&other),
                "{}: {from:?} in {home:?}, {to:?} in {other:?}",
                case.name
            );
        }
    }
    Ok(())
}

#[test]
fn a_zone_that_does_not_exist_has_no_neighbors() -> Result<(), GridError> {
    for case in cases()? {
        assert_eq!(case.layout.neighbors(ZoneId(u32::MAX)), [], "{}", case.name);
    }
    Ok(())
}

/// Near a corner too, where a zone may lie between two of the main directions.
#[test]
fn every_zone_within_reach_is_shown_an_entity() -> Result<(), GridError> {
    for case in cases()? {
        let layout = case.layout.as_ref();
        for position in positions(case.reach) {
            let zone = layout.owner(position);
            let shown = shown_to(layout, zone, position);
            for degrees in (0_u8..=240).step_by(5) {
                let (sin, cos) = (f32::from(degrees) * 1.5).to_radians().sin_cos();
                for far in [SHOWN / 2.0, SHOWN] {
                    let near = layout.owner(Vec3::new(
                        position.x + far * cos,
                        position.y + far * sin,
                        position.z,
                    ));
                    assert!(
                        near == zone || shown.contains(&near),
                        "{}: {near:?} is near {position:?}",
                        case.name
                    );
                }
            }
        }
    }
    Ok(())
}
