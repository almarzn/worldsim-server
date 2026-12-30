//! What the store and the coordinator are told of the zones.

use worldsim_core::{Vec3, ZoneId};
use worldsim_zone_messages::{Load, People, WorldMap};
use worldsim_zones::CellMap;

const WEST: ZoneId = ZoneId(0);
const EAST: ZoneId = ZoneId(1);
/// Field 15, a number, which no version has yet.
const NEW_FIELD: [u8; 2] = [0x78, 7];

/// Two cells of the west beside two of the east.
fn cells() -> Option<CellMap> {
    CellMap::new(
        (0.0, 0.0),
        (4, 1),
        2,
        |column, _| {
            if column < 2 { WEST } else { EAST }
        },
    )
}

#[test]
fn characters_go_with_a_cell() {
    let mut map = WorldMap::new(cells().expect("a map"), |zone| 10 + zone.0);
    assert_eq!([map.characters(WEST), map.characters(EAST)], [10, 11]);
    map.give(1, EAST, 7);
    assert_eq!([map.characters(WEST), map.characters(EAST)], [3, 18]);
    // No more than the zone has.
    map.give(0, EAST, 7);
    assert_eq!([map.characters(WEST), map.characters(EAST)], [0, 21]);
    assert!((0..4).all(|cell| map.cells.owner_of(cell) == Some(EAST)));
    let before = map.clone();
    map.give(0, ZoneId(2), 7);
    map.give(4, WEST, 7);
    assert_eq!(map, before, "no such zone, no such cell");
    assert_eq!(map.characters(ZoneId(2)), 0);
}

#[test]
fn a_map_is_the_same_after_bytes() {
    let map = WorldMap::new(cells().expect("a map"), |zone| zone.0 + 3);
    let bytes = map.encode();
    assert_eq!(WorldMap::decode(&bytes).as_ref(), Some(&map));
    assert_eq!(WorldMap::decode(&bytes[..bytes.len() - 1]), None);
    assert_eq!(WorldMap::decode(&[]), None);
    let newer = [bytes, NEW_FIELD.to_vec()].concat();
    assert_eq!(WorldMap::decode(&newer), Some(map), "of a later version");
}

#[test]
fn bytes_that_make_no_sense_are_no_map() {
    // Two columns, one zone with no character, and one stretch.
    let map = |cells: &[u8], zone: u8| {
        let stretch = [&[0x08], cells, &[0x10, zone]].concat();
        let length = u8::try_from(stretch.len()).expect("a short stretch");
        let bytes = [&[0x18, 2, 0x2a, 1, 0, 0x22, length], stretch.as_slice()].concat();
        WorldMap::decode(&bytes)
    };
    assert!(map(&[4], 0).is_some());
    assert_eq!(map(&[3], 0), None, "half a row");
    assert_eq!(map(&[4], 1), None, "no such zone");
    let most = [0xff, 0xff, 0xff, 0xff, 0x0f];
    assert_eq!(map(&most, 0), None, "too many cells");
}

#[test]
fn a_load_says_who_is_in_each_cell() {
    let at = |x: f32| Vec3::new(x, 50.0, 0.0);
    let cells = cells().expect("a map");
    let players = [at(20.0), at(80.0), at(350.0)].into_iter();
    let load = Load::new(1234, &cells, players, [at(350.0)].into_iter());
    let people = |players, characters| People {
        players,
        characters,
    };
    let expected = [(0, people(2, 0)), (3, people(1, 1))];
    assert_eq!(load.people, expected.into());
    let bytes = load.encode();
    assert_eq!(Load::decode(&bytes).as_ref(), Some(&load));
    assert_eq!(Load::decode(&bytes[..bytes.len() - 1]), None);
    let newer = [bytes, NEW_FIELD.to_vec()].concat();
    assert_eq!(Load::decode(&newer), Some(load), "of a later version");
}
