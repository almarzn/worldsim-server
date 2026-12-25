//! Both stores keep the same promises: in memory, and on a real NATS server that `mise` provides.
#![expect(
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used,
    reason = "a test stops at the first surprise"
)]

use std::{
    fs,
    path::PathBuf,
    process::{Child, Command, Stdio, id},
    time::{Duration, Instant},
};

use worldsim_core::{EntityId, Vec3, ZoneId};
use worldsim_snapshots::{
    Answer, Entity, Epoch, Faults, Group, GroupId, Key, Lease, MemoryStore, NatsStore, Question,
    Record, STOP_AFTER, Saved, SnapshotStore, Stored, TAKE_AFTER,
};

const KEY: Key = Key::Entity(EntityId(7));

#[expect(clippy::disallowed_methods, reason = "a real server needs real time")]
fn wait(time: Duration) {
    std::thread::sleep(time);
}

#[expect(clippy::disallowed_methods, reason = "a real server needs real time")]
fn clock() -> Instant {
    Instant::now()
}

fn asks(store: &mut impl SnapshotStore, question: Question) -> Answer {
    let ticket = store.ask(question);
    let start = clock();
    while start.elapsed() < Duration::from_secs(10) {
        if let Some((answered, answer)) = store.answer() {
            assert_eq!(answered, ticket);
            return answer;
        }
        wait(Duration::from_millis(1));
    }
    panic!("no answer");
}

fn write(key: Key, over: Option<&Stored>, value: &[u8]) -> Question {
    Question::Write {
        key,
        over: over.map(|stored| stored.version),
        value: value.to_vec(),
    }
}

fn read(store: &mut impl SnapshotStore, key: Key) -> Option<Stored> {
    let answer = asks(store, Question::Read(key));
    let Answer::Found(found) = answer else {
        panic!("{answer:?}");
    };
    found
}

/// What every store promises.
fn contract(one: &mut impl SnapshotStore, two: &mut impl SnapshotStore) {
    assert_eq!(read(one, KEY), None);
    assert_eq!(asks(one, Question::Entities), Answer::Entities(Vec::new()));

    let Answer::Written(first) = asks(one, write(KEY, None, b"first")) else {
        panic!("nothing was there");
    };
    let stored = read(two, KEY).unwrap();
    assert_eq!((stored.version, &*stored.value), (first, &b"first"[..]));

    // Someone who thinks that there is no record, then someone with an old version.
    assert_eq!(asks(two, write(KEY, None, b"other")), Answer::Refused);
    let Answer::Written(second) = asks(two, write(KEY, Some(&stored), b"second")) else {
        panic!("the version was right");
    };
    assert!(second > first);
    assert_eq!(
        asks(one, write(KEY, Some(&stored), b"late")),
        Answer::Refused
    );
    assert_eq!(read(one, KEY).unwrap().value, b"second");

    // Only the entities come in the list, each once, with its last version.
    for key in [
        Key::Entity(EntityId(8)),
        Key::Group(GroupId(7)),
        Key::Connection(EntityId(7)),
        Key::Lease(ZoneId(0)),
    ] {
        assert!(matches!(
            asks(one, write(key, None, b"x")),
            Answer::Written(_)
        ));
    }
    let Answer::Entities(mut all) = asks(one, Question::Entities) else {
        panic!("a list");
    };
    all.sort_by_key(|(id, _)| *id);
    let all: Vec<_> = all.iter().map(|(id, one)| (id.0, &*one.value)).collect();
    assert_eq!(all, [(7, &b"second"[..]), (8, &b"x"[..])]);
}

#[test]
fn the_store_in_memory_keeps_the_promises() {
    let store = MemoryStore::new(1, Faults::NONE);
    contract(&mut store.client(), &mut store.client());
}

struct Server {
    process: Child,
    dir: PathBuf,
    address: String,
}

impl Server {
    fn start(name: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("store-{name}-{}", id()));
        fs::create_dir_all(&dir).unwrap();
        let process = Self::spawn(&dir, "-1");
        let ports = dir.join(format!("nats-server_{}.ports", process.id()));
        let address = (0..1000)
            .find_map(|_| {
                wait(Duration::from_millis(10));
                let ports = fs::read_to_string(&ports).ok()?;
                let (_, address) = ports.split_once("nats://")?;
                Some(address.split_once('"')?.0.to_owned())
            })
            .unwrap();
        Self {
            process,
            dir,
            address,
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

#[test]
fn the_store_on_nats_keeps_the_promises() {
    let server = Server::start("contract");
    let connect = || NatsStore::connect(&[&server.address], 1).unwrap();
    contract(&mut connect(), &mut connect());
}

#[test]
fn nats_says_that_it_does_not_answer_then_keeps_what_it_had() {
    let mut server = Server::start("restart");
    let mut store = NatsStore::connect(&[&server.address], 1).unwrap();
    assert!(matches!(
        asks(&mut store, write(KEY, None, b"kept")),
        Answer::Written(_)
    ));
    server.kill();
    let start = clock();
    assert_eq!(asks(&mut store, Question::Read(KEY)), Answer::Silence);
    assert!(start.elapsed() < Duration::from_secs(1));
    server.restart();
    let back = (0..200).find_map(|_| {
        let Answer::Found(found) = asks(&mut store, Question::Read(KEY)) else {
            wait(Duration::from_millis(50));
            return None;
        };
        found
    });
    assert_eq!(back.unwrap().value, b"kept");
}

#[test]
fn a_record_says_what_was_written_and_noise_is_no_record() {
    let entity = Entity {
        group: GroupId(3),
        epoch: Epoch(4),
        away: true,
        saved: Some(Saved {
            position: Vec3::new(1.5, -2.25, 0.1),
            heading: 3.0,
        }),
    };
    assert_eq!(Entity::decode(&entity.encode()), Some(entity));
    let group = Group {
        zone: ZoneId(1),
        epoch: Epoch(9),
    };
    assert_eq!(Group::decode(&group.encode()), Some(group));
    assert_eq!(Entity::decode(b"\xff\xff"), None);
    let lost = Entity {
        saved: Some(Saved {
            position: Vec3::new(f32::NAN, 0.0, 0.0),
            heading: 0.0,
        }),
        ..entity
    };
    assert_eq!(Entity::decode(&lost.encode()), None);
}

const STEP: Duration = Duration::from_millis(50);

/// Two servers want the same zone, and each is cut off from the store in turn. Returns how long the zone stayed
/// without a server at most, and how many steps each server held it.
fn rivals(seed: u64, faults: Faults) -> (Duration, [u32; 2]) {
    let store = MemoryStore::new(seed, faults);
    let mut servers = [1, 2].map(|name| (Lease::new(ZoneId(0), name), store.client()));
    let cables = servers.each_ref().map(|(_, client)| client.cable());
    let (mut empty, mut longest) = (Duration::ZERO, Duration::ZERO);
    let mut held = [0, 0];
    for step in 0..2400_u32 {
        let now = STEP * step;
        store.advance(now);
        // 20 s each, then both connected.
        for (n, cable) in (0_u32..).zip(&cables) {
            cable(step / 400 % 3 != n);
        }
        for (lease, client) in &mut servers {
            while let Some((ticket, answer)) = client.answer() {
                assert_eq!(lease.hear(now, ticket, answer, client), None);
            }
            lease.update(now, client);
        }
        let holds = servers.each_ref().map(|(lease, _)| lease.holds(now));
        assert_ne!(holds, [true, true], "seed {seed} at {now:?}");
        for (held, holds) in held.iter_mut().zip(holds) {
            *held += u32::from(holds);
        }
        empty = if holds == [false, false] {
            empty + STEP
        } else {
            Duration::ZERO
        };
        longest = longest.max(empty);
    }
    (longest, held)
}

#[test]
fn two_servers_never_hold_the_lease_together() {
    // Most answers come too late, and writes arrive after later ones.
    let faults = Faults {
        lost: 5,
        longest_delay: Duration::from_millis(400),
    };
    let held = (0..200).map(|seed| rivals(seed, faults).1);
    let held = held.fold([0, 0], |[a, b], [c, d]| [a + c, b + d]);
    assert!(held.iter().all(|&steps| steps > 1000), "{held:?}");
}

#[test]
fn a_zone_does_not_stay_empty_when_its_server_is_cut_off() {
    let faults = Faults {
        lost: 1,
        longest_delay: Duration::from_millis(20),
    };
    for seed in 0..200 {
        let (empty, held) = rivals(seed, faults);
        assert!(empty < Duration::from_secs(8), "seed {seed}: {empty:?}");
        assert!(held.iter().all(|&steps| steps > 0), "seed {seed}: {held:?}");
    }
}

#[test]
fn the_first_server_does_not_wait_and_the_next_one_waits_for_the_end_of_the_lease() {
    let store = MemoryStore::new(1, Faults::NONE);
    let run = |lease: &mut Lease, client: &mut worldsim_snapshots::MemoryClient, now| {
        store.advance(now);
        lease.update(now, client);
        while let Some((ticket, answer)) = client.answer() {
            lease.hear(now, ticket, answer, client);
        }
        lease.holds(now)
    };
    let (mut one, mut first) = (Lease::new(ZoneId(0), 1), store.client());
    assert!((0..5).any(|n| run(&mut one, &mut first, STEP * n)));
    drop(first);
    let (mut two, mut second) = (Lease::new(ZoneId(0), 2), store.client());
    let start = STEP * 5;
    let taken = (0..400)
        .map(|n| start + STEP * n)
        .find(|&now| run(&mut two, &mut second, now))
        .unwrap();
    let waited = taken.saturating_sub(start);
    assert!(
        waited >= TAKE_AFTER && waited < TAKE_AFTER + Duration::from_secs(1),
        "{waited:?}"
    );
    assert!(!one.holds(STEP * 5 + STOP_AFTER));
}
