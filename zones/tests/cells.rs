//! Which cells a [`CellMap`] has, and what it takes from bytes.

use worldsim_core::{Vec3, ZoneId};
use worldsim_zones::{CellMap, ZoneLayout};

/// Zone 1 has the middle column of three, and zone 2 has nothing.
fn map() -> Option<CellMap> {
    CellMap::new((-150.0, 0.0), (3, 4), 3, |column, _| {
        ZoneId(u32::from(column == 1))
    })
}

fn owner(map: &CellMap, x: f32, y: f32) -> u32 {
    map.owner(Vec3::new(x, y, 0.0)).0
}

#[test]
fn a_line_belongs_to_the_cell_east_or_north_of_it() {
    let mut map = map().expect("a sound map");
    assert_eq!(owner(&map, (-50.0_f32).next_down(), 0.0), 0);
    assert_eq!(owner(&map, -50.0, 0.0), 1);
    assert_eq!(owner(&map, 50.0_f32.next_down(), 0.0), 1);
    assert_eq!(owner(&map, 50.0, 0.0), 0);
    map.give(map.cell(Vec3::new(0.0, 100.0, 0.0)), ZoneId(2));
    assert_eq!(owner(&map, 0.0, 100.0_f32.next_down()), 1);
    assert_eq!(owner(&map, 0.0, 100.0), 2);
    assert_eq!(owner(&map, 0.0, 200.0), 1);
}

#[test]
fn the_outer_cells_own_what_lies_beyond() {
    let mut map = map().expect("a sound map");
    map.give(0, ZoneId(2));
    for far in [-1e9, f32::NEG_INFINITY, f32::NAN] {
        assert_eq!(owner(&map, far, far), 2);
    }
    map.give(11, ZoneId(1));
    assert_eq!(owner(&map, 1e9, f32::INFINITY), 1);
}

#[test]
fn a_cell_goes_only_to_a_zone_of_the_map() {
    let mut map = map().expect("a sound map");
    let before = map.clone();
    map.give(0, ZoneId(3));
    map.give(12, ZoneId(1));
    assert_eq!(map, before);
}

#[test]
fn a_cell_is_beside_two_to_four_others() {
    let map = map().expect("a sound map");
    let beside = |cell| map.beside(cell).collect::<Vec<_>>();
    assert_eq!(beside(0), [1, 3]);
    assert_eq!(beside(4), [1, 3, 5, 7]);
    assert_eq!(beside(11), [8, 10]);
}

#[test]
fn a_map_is_the_same_after_bytes() {
    let map = map().expect("a sound map");
    let bytes = map.encode();
    assert_eq!(CellMap::decode(&bytes), Some(map));
    for length in 0..bytes.len() {
        // Without its last stretches, it is a whole map only after a whole row.
        if let Some(shorter) = CellMap::decode(&bytes[..length]) {
            assert!(shorter.len() % 3 == 0 && shorter.len() < 12);
        }
    }
}

#[test]
fn what_makes_no_sense_is_no_map() {
    let new = |west, columns, rows, owner| {
        CellMap::new((west, 0.0), (columns, rows), 2, move |_, _| ZoneId(owner))
    };
    assert!(new(0.0, 1, 1, 1).is_some());
    assert!(new(0.0, 1, 1, 2).is_none(), "no such zone");
    assert!(new(0.0, 0, 5, 0).is_none(), "no cell");
    assert!(new(0.0, usize::MAX, 2, 0).is_none(), "too many");
    assert!(new(f32::NAN, 1, 1, 0).is_none());
    let mut bytes = new(0.0, 1, 1, 1).expect("a sound map").encode();
    // The length of the only stretch.
    bytes[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(CellMap::decode(&bytes), None);
}
