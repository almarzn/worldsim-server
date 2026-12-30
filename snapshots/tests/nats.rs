//! The store on NATS keeps the promises, against a real server. `mise` provides `nats-server`.

#![expect(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::disallowed_methods,
    reason = "a test stops at the first surprise, and a real server needs real time"
)]

mod contract;

use std::{
    fs,
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use contract::{Bench, ask, record};
use worldsim_core::{EntityId, ZoneId};
use worldsim_snapshots::{Answer, NatsStore, NatsStoreError, NatsStoreOptions, Question, Store};

const TICK: Duration = Duration::from_millis(10);

struct Server {
    process: Child,
    dir: PathBuf,
    address: String,
    started: Instant,
}

impl Server {
    fn start(test: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("store-{test}"));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).unwrap();
        let process = Self::spawn(&dir, "-1");
        let ports = dir.join(format!("nats-server_{}.ports", process.id()));
        let address = (0..500).find_map(|_| {
            thread::sleep(TICK);
            let ports = fs::read_to_string(&ports).ok()?;
            let (_, address) = ports.split_once("nats://")?;
            Some(address.split_once('"')?.0.to_owned())
        });
        Self {
            process,
            dir,
            address: address.unwrap(),
            started: Instant::now(),
        }
    }

    fn spawn(dir: &PathBuf, port: &str) -> Child {
        Command::new("nats-server")
            .args(["--jetstream", "--addr", "127.0.0.1", "--port", port])
            .arg("--store_dir")
            .arg(dir)
            .arg("--ports_file_dir")
            .arg(dir)
            .stderr(Stdio::null())
            .spawn()
            .expect("`nats-server` is missing. Run the tests with `mise run check:test`.")
    }

    fn kill(&mut self) {
        self.process.kill().unwrap();
        self.process.wait().unwrap();
    }

    /// Comes back at the same address, with what it had stored.
    fn restart(&mut self) {
        let port = self.address.rsplit_once(':').unwrap().1;
        self.process = Self::spawn(&self.dir, port);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.process.kill().ok();
        self.process.wait().ok();
        fs::remove_dir_all(&self.dir).ok();
    }
}

impl Bench for Server {
    type Store = NatsStore;

    fn store(&mut self) -> NatsStore {
        let options = NatsStoreOptions {
            copies: 1,
            retry_after: Duration::from_millis(200),
        };
        NatsStore::connect(&[&self.address], options).unwrap()
    }

    fn draw_first(store: &mut NatsStore, map: &[u8]) {
        store.draw_first(map);
    }

    fn now(&self) -> Duration {
        self.started.elapsed()
    }

    fn pass(&mut self) {
        thread::sleep(TICK);
    }
}

#[test]
fn an_entity_only_goes_to_a_higher_epoch() {
    contract::an_entity_only_goes_to_a_higher_epoch(&mut Server::start("epochs"));
}

#[test]
fn anyone_can_ask_who_has_an_entity() {
    contract::anyone_can_ask_who_has_an_entity(&mut Server::start("finds"));
}

#[test]
fn only_the_owner_saves() {
    contract::only_the_owner_saves(&mut Server::start("saves"));
}

#[test]
fn what_is_loaded_gets_a_new_epoch() {
    contract::what_is_loaded_gets_a_new_epoch(&mut Server::start("loads"));
}

#[test]
fn a_new_server_loads_its_zone_and_no_other() {
    contract::a_new_server_loads_its_zone_and_no_other(&mut Server::start("zones"));
}

#[test]
fn maps_follow_each_other_one_at_a_time() {
    contract::maps_follow_each_other_one_at_a_time(&mut Server::start("maps"));
}

#[test]
fn one_server_has_a_zone_until_it_stops() {
    contract::one_server_has_a_zone_until_it_stops(&mut Server::start("leases"));
}

#[test]
fn a_server_that_restarts_forgets_neither_a_record_nor_a_lease() {
    let mut server = Server::start("restart");
    let (mut first, mut second) = (server.store(), server.store());
    let zone = ZoneId(0);
    let hold = |number| Question::Hold { zone, number };
    let leased = ask(&mut server, &mut first, hold(1), 1);
    assert!(matches!(leased[..], [Answer::Held { .. }]), "{leased:?}");
    let entity = EntityId(7);
    let take = Question::Take {
        entity,
        record: record(zone, 1, "enters"),
    };
    ask(&mut server, &mut first, take, 1);

    server.kill();
    // Asked while nobody answers.
    first.ask(Question::Load { entity, zone });
    thread::sleep(Duration::from_millis(500));
    server.restart();
    let deadline = server.now() + Duration::from_secs(10);
    let loaded = std::iter::repeat_with(|| {
        thread::sleep(TICK);
        first.answer()
    })
    .take_while(|_| server.started.elapsed() < deadline)
    .find_map(|answer| answer);
    let expected = Answer::Loaded {
        entity,
        record: record(zone, 2, "enters"),
    };
    assert_eq!(loaded, Some(expected));
    let other = ask(&mut server, &mut second, hold(1), 1);
    assert_eq!(other, [Answer::NotHeld { number: 1 }]);
}

#[test]
fn a_store_keeps_the_split_that_it_began_with() {
    let mut server = Server::start("split");
    let first = server.store();
    first.check_split("two zones").expect("a new store");
    server.store().check_split("two zones").expect("the same");
    let other = server.store().check_split("four zones");
    assert!(matches!(other, Err(NatsStoreError::OtherSplit(of)) if of == "two zones"));
}

#[test]
fn no_two_servers_get_the_same_number() {
    let mut server = Server::start("number");
    let stores: Vec<NatsStore> = (0..4).map(|_| server.store()).collect();
    let mut numbers: Vec<u32> = thread::scope(|scope| {
        let asking: Vec<_> = stores
            .iter()
            .map(|store| scope.spawn(|| [store.next_number(), store.next_number()]))
            .collect();
        asking
            .into_iter()
            .flat_map(|one| one.join().expect("numbers"))
            .collect()
    });
    numbers.sort_unstable();
    numbers.dedup();
    assert_eq!(numbers.len(), 8);
}
