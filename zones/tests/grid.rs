//! Where the lines of a [`FixedGrid`] are, and which grids cannot be built.

use std::num::NonZeroU16;

use worldsim_core::{Vec3, ZoneId};
use worldsim_zones::{FixedGrid, GridError, MAX_COORDINATE, MIN_ZONE_SIDE, ZoneLayout};

fn grid(west: f32, south: f32, side: f32, columns: u16, rows: u16) -> Result<FixedGrid, GridError> {
    // Zero overflows, which fails the test.
    let count = |value: u16| NonZeroU16::MIN.saturating_add(value - 1);
    FixedGrid::new(west, south, side, count(columns), count(rows))
}

/// Columns meet at x = -600, 0 and 600, rows at y = -300 and 300.
///
/// ```text
///  8  9 10 11
///  4  5  6  7
///  0  1  2  3
/// ```
fn four_by_three() -> Result<FixedGrid, GridError> {
    grid(-1_200.0, -900.0, 600.0, 4, 3)
}

fn owner(layout: &FixedGrid, x: f32, y: f32) -> u32 {
    layout.owner(Vec3::new(x, y, 0.0)).0
}

#[test]
fn a_line_belongs_to_the_zone_east_or_north_of_it() -> Result<(), GridError> {
    let grid = four_by_three()?;
    for (column, line) in [(1, -600.0_f32), (2, 0.0), (3, 600.0)] {
        assert_eq!(owner(&grid, line, -600.0), column);
        assert_eq!(owner(&grid, line.next_down(), -600.0), column - 1);
    }
    for (row, line) in [(1, -300.0_f32), (2, 300.0)] {
        assert_eq!(owner(&grid, -900.0, line), 4 * row);
        assert_eq!(owner(&grid, -900.0, line.next_down()), 4 * (row - 1));
    }
    assert_eq!(owner(&grid, -0.0, -600.0), 2);
    assert_eq!(owner(&grid, 0.0, 300.0), 10);
    Ok(())
}

#[test]
fn the_outer_zones_own_what_lies_beyond_the_grid() -> Result<(), GridError> {
    let grid = four_by_three()?;
    assert_eq!(owner(&grid, -5_000.0, -5_000.0), 0);
    assert_eq!(owner(&grid, 5_000.0, -5_000.0), 3);
    assert_eq!(owner(&grid, -5_000.0, 5_000.0), 8);
    assert_eq!(owner(&grid, f32::MAX, f32::MAX), 11);
    assert_eq!(owner(&grid, f32::INFINITY, f32::NEG_INFINITY), 3);
    assert_eq!(owner(&grid, f32::NAN, 0.0), 4);
    assert_eq!(owner(&grid, 0.0, f32::NAN), 2);
    assert_eq!(grid.owner(Vec3::new(0.0, 0.0, f32::NAN)), ZoneId(6));
    Ok(())
}

#[test]
fn neighbors_include_the_diagonals() -> Result<(), GridError> {
    let grid = four_by_three()?;
    let neighbors = |zone| {
        grid.neighbors(ZoneId(zone))
            .iter()
            .map(|z| z.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(neighbors(0), [1, 4, 5]);
    assert_eq!(neighbors(2), [1, 3, 5, 6, 7]);
    assert_eq!(neighbors(5), [0, 1, 2, 4, 6, 8, 9, 10]);
    assert_eq!(neighbors(11), [6, 7, 10]);
    assert_eq!(neighbors(12), []);
    Ok(())
}

#[test]
fn a_zone_narrower_than_two_bands_is_refused() {
    for side in [
        MIN_ZONE_SIDE.next_down(),
        0.0,
        -600.0,
        f32::NAN,
        f32::NEG_INFINITY,
    ] {
        assert_eq!(
            grid(0.0, 0.0, side, 2, 2).err(),
            Some(GridError::ZoneTooSmall),
            "{side}"
        );
    }
    assert!(grid(0.0, 0.0, MIN_ZONE_SIDE, 2, 2).is_ok());
}

#[test]
fn a_grid_that_reaches_too_far_is_refused() {
    for (west, south, side) in [
        (f32::NAN, 0.0, 600.0),
        (0.0, f32::INFINITY, 600.0),
        (-MAX_COORDINATE - 1.0, 0.0, 600.0),
        (MAX_COORDINATE - 600.0, 0.0, 600.0),
        (0.0, MAX_COORDINATE - 600.0, 600.0),
        (0.0, 0.0, f32::INFINITY),
    ] {
        assert_eq!(
            grid(west, south, side, 2, 2).err(),
            Some(GridError::OutOfRange),
            "{west} {south} {side}"
        );
    }
    assert!(grid(-MAX_COORDINATE, MAX_COORDINATE - 1_200.0, 600.0, 2, 2).is_ok());
}

#[test]
fn an_entity_crosses_once_it_is_75_m_past_the_line() {
    let two = NonZeroU16::MIN.saturating_add(1);
    let Ok(grid) = FixedGrid::new(-600.0, -600.0, 600.0, two, two) else {
        panic!("a grid that makes sense")
    };
    let from_the_south_west =
        |x, y| worldsim_zones::crosses_to(&grid, ZoneId(0), Vec3::new(x, y, 0.0));
    assert_eq!(from_the_south_west(-1.0, -50.0), None);
    assert_eq!(from_the_south_west(74.0, -50.0), None);
    assert_eq!(from_the_south_west(76.0, -50.0), Some(ZoneId(1)));
    assert_eq!(from_the_south_west(-50.0, 76.0), Some(ZoneId(2)));
    // Past the corner, the zone that owns the place gets it.
    assert_eq!(from_the_south_west(50.0, 50.0), None);
    assert_eq!(from_the_south_west(60.0, 60.0), Some(ZoneId(3)));
}
