//! The store in memory keeps the promises.

mod contract;

use std::time::Duration;

use contract::Bench;
use worldsim_snapshots::{MemorySnapshots, MemoryStore};

#[derive(Default)]
struct Memory {
    snapshots: MemorySnapshots,
    now: Duration,
}

impl Bench for Memory {
    type Store = MemoryStore;

    fn store(&mut self) -> MemoryStore {
        self.snapshots.store()
    }

    fn draw_first(store: &mut MemoryStore, map: &[u8]) {
        store.draw_first(map);
    }

    fn now(&self) -> Duration {
        self.now
    }

    fn pass(&mut self) {
        self.now += Duration::from_millis(10);
        self.snapshots.advance(self.now);
    }
}

#[test]
fn an_entity_only_goes_to_a_higher_epoch() {
    contract::an_entity_only_goes_to_a_higher_epoch(&mut Memory::default());
}

#[test]
fn anyone_can_ask_who_has_an_entity() {
    contract::anyone_can_ask_who_has_an_entity(&mut Memory::default());
}

#[test]
fn only_the_owner_saves() {
    contract::only_the_owner_saves(&mut Memory::default());
}

#[test]
fn what_is_loaded_gets_a_new_epoch() {
    contract::what_is_loaded_gets_a_new_epoch(&mut Memory::default());
}

#[test]
fn a_new_server_loads_its_zone_and_no_other() {
    contract::a_new_server_loads_its_zone_and_no_other(&mut Memory::default());
}

#[test]
fn maps_follow_each_other_one_at_a_time() {
    contract::maps_follow_each_other_one_at_a_time(&mut Memory::default());
}

#[test]
fn one_server_has_a_zone_until_it_stops() {
    contract::one_server_has_a_zone_until_it_stops(&mut Memory::default());
}
