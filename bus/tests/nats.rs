//! The bus on NATS keeps the promises, against a real server. `mise` provides `nats-server`.

#![expect(
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used,
    reason = "a test stops at the first surprise"
)]

mod contract;

use std::{
    fs,
    io::{Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio, id},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, SystemTime},
};

use contract::{Bench, TICK, name};
use worldsim_bus::{
    Edge, MustArrive, Nats, NatsOptions, Place, Reader, WorldBus, ZoneBus, ZoneNews,
};
use worldsim_core::ZoneId;
use worldsim_world_messages::{
    Ending, Filter, IntentionId, Outcome, Timestamp, WorldMessage, WorldNews,
};

const OPTIONS: NatsOptions = NatsOptions {
    copies: 1,
    keep_for: Duration::from_hours(1),
    retry_after: Duration::from_millis(100),
    answer_within: Duration::from_millis(100),
};

/// The time to answer of production.
const PATIENT: NatsOptions = NatsOptions {
    answer_within: Duration::from_secs(5),
    ..OPTIONS
};

#[expect(clippy::disallowed_methods, reason = "a real server needs real time")]
fn wait(time: Duration) {
    std::thread::sleep(time);
}

struct Server {
    process: Child,
    dir: PathBuf,
    address: String,
}

impl Server {
    fn start() -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("nats-{}", id()));
        fs::create_dir_all(&dir).unwrap();
        let process = Self::spawn(&dir, "-1");
        let ports = dir.join(format!("nats-server_{}.ports", process.id()));
        let address = (0..500)
            .find_map(|_| {
                wait(TICK);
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

/// The way between a program and a server. A machine that loses power at one end closes nothing, and answers nothing.
struct Wire {
    address: String,
    connections: Arc<Mutex<Vec<Connection>>>,
    ignore_next: Arc<AtomicBool>,
}

struct Connection {
    /// Only there to stay open.
    _client: TcpStream,
    server: TcpStream,
    cut: Arc<AtomicBool>,
}

impl Connection {
    fn open(client: TcpStream, server: &str) -> Self {
        let server = TcpStream::connect(server).unwrap();
        let cut = Arc::new(AtomicBool::new(false));
        for (from, to) in [(&client, &server), (&server, &client)] {
            let (mut from, mut to) = (from.try_clone().unwrap(), to.try_clone().unwrap());
            let cut = cut.clone();
            thread::spawn(move || {
                let mut bytes = [0; 4096];
                while let Ok(length @ 1..) = from.read(&mut bytes)
                    && !cut.load(Ordering::Relaxed)
                    && to.write_all(&bytes[..length]).is_ok()
                {}
            });
        }
        Self {
            _client: client,
            server,
            cut,
        }
    }
}

impl Wire {
    fn to(server: &Server) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let wire = Self {
            address: listener.local_addr().unwrap().to_string(),
            connections: Arc::default(),
            ignore_next: Arc::default(),
        };
        let (connections, ignore_next) = (wire.connections.clone(), wire.ignore_next.clone());
        let server = server.address.clone();
        thread::spawn(move || {
            let mut ignored = Vec::new();
            for client in listener.incoming().map(Result::unwrap) {
                if ignore_next.swap(false, Ordering::Relaxed) {
                    ignored.push(client);
                } else {
                    let connection = Connection::open(client, &server);
                    connections.lock().unwrap().push(connection);
                }
            }
        });
        wire
    }

    fn cut(&self) -> MutexGuard<'_, Vec<Connection>> {
        let connections = self.connections.lock().unwrap();
        for connection in &*connections {
            connection.cut.store(true, Ordering::Relaxed);
        }
        connections
    }

    /// The program is gone, and the server does not know.
    fn program_loses_power(&self) {
        drop(self.cut());
    }

    /// The next connection gets no answer either: a program that looks for another machine can try the dead one first.
    /// The ones after that reach the server, as if it ran on another machine.
    fn server_loses_power(&self) {
        self.ignore_next.store(true, Ordering::Relaxed);
        for connection in &*self.cut() {
            connection.server.shutdown(Shutdown::Both).unwrap();
        }
    }
}

struct NatsBench {
    nats: Nats,
    server: Server,
}

impl NatsBench {
    fn new() -> Self {
        Self::with(OPTIONS)
    }

    fn with(options: NatsOptions) -> Self {
        let server = Server::start();
        let nats = Nats::connect(&[&server.address], options).unwrap();
        Self { nats, server }
    }
}

impl Bench for NatsBench {
    fn world(&mut self, reader: Reader, filters: &[Filter]) -> Box<dyn WorldBus> {
        Box::new(self.nats.world(reader, filters))
    }

    fn zone(&mut self, place: Place) -> Box<dyn ZoneBus> {
        Box::new(self.nats.zone(place))
    }

    fn inject(&mut self, subject: &str, payload: &[u8]) {
        let (subject, payload) = (subject.to_owned(), payload.to_vec());
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let client = async_nats::connect(&self.server.address).await.unwrap();
            client.publish(subject, payload.into()).await.unwrap();
            client.flush().await.unwrap();
        });
    }

    #[expect(clippy::disallowed_methods, reason = "a real server has a real clock")]
    fn now(&self) -> Timestamp {
        let since_epoch = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap();
        Timestamp(u64::try_from(since_epoch.as_millis()).unwrap())
    }

    fn pass(&mut self) {
        wait(TICK);
    }

    fn long(&self) -> usize {
        50
    }
}

macro_rules! on_nats {
    ($($promise:ident,)*) => {
        $(
            #[test]
            fn $promise() {
                contract::$promise(&mut NatsBench::new());
            }
        )*
    };
}
contract::each_promise!(on_nats);

/// Lets time pass until `step` returns true.
fn wait_until(bench: &mut NatsBench, what: &str, mut step: impl FnMut() -> bool) {
    for _ in 0..20 * bench.long() {
        if step() {
            return;
        }
        bench.pass();
    }
    panic!("waited too long for {what}");
}

fn outcome(id: u128) -> WorldMessage {
    WorldMessage::Outcome(Outcome {
        intention: IntentionId(id),
        about: name("group-1"),
        ending: Ending::Done,
    })
}

#[test]
fn a_module_that_comes_back_reads_each_message_once() {
    let mut bench = NatsBench::with(PATIENT);
    let mut writer = bench.world(Reader::Resume(name("writer")), &[]);
    for id in 0..150 {
        writer.publish(&outcome(id)).unwrap();
    }
    let mut stored = 0;
    wait_until(&mut bench, "the outcomes to be stored", || {
        stored += std::iter::from_fn(|| writer.receive()).count();
        stored == 150
    });

    let mut module = bench.world(Reader::Resume(name("module")), &[Filter::outcomes()]);
    let now = bench.now();
    module.catch_up(now);
    let mut read = 0;
    wait_until(&mut bench, "the module to be caught up", || {
        while let Some(news) = module.receive() {
            match news {
                WorldNews::Message { delivery, .. } => {
                    read += 1;
                    // One transaction. The last of 100 waits for longer than `retry_after`.
                    wait(Duration::from_millis(5));
                    module.acknowledge(delivery);
                }
                WorldNews::CaughtUp(_) => return true,
                WorldNews::Stored(_) | WorldNews::Refused { .. } => {}
            }
        }
        false
    });
    assert_eq!(read, 150);
}

/// Acknowledges everything until the reader is caught up, and returns it.
fn read_everything(bench: &mut NatsBench, reader: &mut dyn WorldBus) -> Vec<WorldMessage> {
    let now = bench.now();
    reader.catch_up(now);
    let mut read = Vec::new();
    wait_until(bench, "the reader to be caught up", || {
        while let Some(news) = reader.receive() {
            match news {
                WorldNews::Message { delivery, message } => {
                    reader.acknowledge(delivery);
                    read.push(message);
                }
                WorldNews::CaughtUp(_) => return true,
                WorldNews::Stored(_) | WorldNews::Refused { .. } => {}
            }
        }
        false
    });
    read
}

#[test]
fn a_server_that_comes_back_without_its_disk_works_again() {
    let mut bench = NatsBench::new();
    let mut writer = bench.world(Reader::Resume(name("writer")), &[]);
    let since = bench.now().before(Duration::from_mins(1));
    let start_readers = |bench: &mut NatsBench| {
        [Reader::Resume(name("module")), Reader::Since(since)]
            .map(|reader| bench.world(reader, &[Filter::outcomes()]))
    };
    let mut publish = |bench: &mut NatsBench, id| {
        let ticket = writer.publish(&outcome(id)).unwrap();
        wait_until(bench, "the outcome to be stored", || {
            writer.receive() == Some(WorldNews::Stored(ticket))
        });
    };
    let lose_the_disk = |bench: &mut NatsBench| {
        bench.server.kill();
        fs::remove_dir_all(&bench.server.dir).unwrap();
        fs::create_dir_all(&bench.server.dir).unwrap();
        bench.server.restart();
    };

    let mut readers = start_readers(&mut bench);
    publish(&mut bench, 1);
    for reader in &mut readers {
        assert!(read_everything(&mut bench, &mut **reader).contains(&outcome(1)));
    }
    lose_the_disk(&mut bench);
    for reader in &mut readers {
        read_everything(&mut bench, &mut **reader);
    }
    drop(readers);
    lose_the_disk(&mut bench);
    publish(&mut bench, 2);
    for reader in &mut start_readers(&mut bench) {
        assert!(read_everything(&mut bench, &mut **reader).contains(&outcome(2)));
    }
}

#[test]
fn a_module_that_loses_power_leaves_the_messages_to_the_next_one() {
    let mut bench = NatsBench::with(PATIENT);
    let start_module =
        |nats: &Nats| nats.world(Reader::Resume(name("module")), &[Filter::outcomes()]);
    let wire = Wire::to(&bench.server);
    let dead = Nats::connect(&[&wire.address], PATIENT).unwrap();
    let mut module = start_module(&dead);
    let mut writer = bench.world(Reader::Resume(name("writer")), &[]);
    writer.publish(&outcome(0)).unwrap();
    wait_until(&mut bench, "the module to read", || {
        module.receive().is_some_and(|news| match news {
            WorldNews::Message { delivery, .. } => {
                module.acknowledge(delivery);
                true
            }
            WorldNews::Stored(_) | WorldNews::CaughtUp(_) | WorldNews::Refused { .. } => false,
        })
    });
    for _ in 0..bench.long() {
        bench.pass();
    }
    wire.program_loses_power();
    drop((module, dead));

    let mut module = start_module(&bench.nats);
    // NATS still sends messages to the dead module, until its last request ends.
    for _ in 0..5 * bench.long() {
        bench.pass();
    }
    for id in 1..=20 {
        writer.publish(&outcome(id)).unwrap();
    }
    let mut read = 0;
    let published_at = bench.now();
    wait_until(&mut bench, "the outcomes", || {
        read += std::iter::from_fn(|| module.receive())
            .filter(|news| matches!(news, WorldNews::Message { .. }))
            .count();
        read == 20
    });
    let waited = bench.now().0 - published_at.0;
    // A message sent to the dead module only comes back after `answer_within`.
    assert!(waited < 4000, "{waited} ms");
}

/// A zone server stops after 3 s without the store. Losing power must not cut it off for longer, give or take a second
/// for a busy machine.
#[test]
fn a_machine_that_loses_power_cuts_nobody_off_for_long() {
    let server = Server::start();
    let wire = Wire::to(&server);
    let nats = Nats::connect(&[&wire.address], OPTIONS).unwrap();
    let mut bench = NatsBench { nats, server };
    let mut writer = bench.world(Reader::Resume(name("writer")), &[]);
    let mut reader = bench.world(Reader::Resume(name("reader")), &[Filter::outcomes()]);
    let mut wait_for = |bench: &mut NatsBench, wanted: WorldMessage| {
        wait_until(bench, "the outcome", || {
            while let Some(news) = reader.receive() {
                if let WorldNews::Message { delivery, message } = news {
                    reader.acknowledge(delivery);
                    if message == wanted {
                        return true;
                    }
                }
            }
            false
        });
    };
    writer.publish(&outcome(1)).unwrap();
    wait_for(&mut bench, outcome(1));

    wire.server_loses_power();
    let lost_at = bench.now();
    writer.publish(&outcome(2)).unwrap();
    wait_for(&mut bench, outcome(2));
    let cut_off = bench.now().0 - lost_at.0;
    assert!(cut_off < 4000, "{cut_off} ms");
}

#[test]
fn a_server_that_dies_loses_nothing_that_must_be_kept() {
    let handover = MustArrive::Handover(Edge {
        from: ZoneId(1),
        to: ZoneId(2),
        payload: vec![1],
    });
    let mut bench = NatsBench::new();
    let mut writer = bench.world(Reader::Resume(name("writer")), &[]);
    let mut reader = bench.world(Reader::Resume(name("reader")), &[Filter::outcomes()]);
    let mut sender = bench.zone(Place::Zone(ZoneId(1)));
    let mut receiver = bench.zone(Place::Zone(ZoneId(2)));

    let before = writer.publish(&outcome(1)).unwrap();
    wait_until(&mut bench, "the first outcome to be stored", || {
        writer.receive() == Some(WorldNews::Stored(before))
    });
    bench.server.kill();
    let while_down = writer.publish(&outcome(2)).unwrap();
    let ticket = sender.send_until_acknowledged(handover.clone()).unwrap();
    for _ in 0..bench.long() {
        bench.pass();
    }
    assert_eq!(writer.receive(), None);
    assert_eq!(sender.receive(), None);
    bench.server.restart();

    wait_until(&mut bench, "the second outcome to be stored", || {
        writer.receive() == Some(WorldNews::Stored(while_down))
    });
    let mut missing = vec![outcome(1), outcome(2)];
    wait_until(&mut bench, "both outcomes", || {
        while let Some(news) = reader.receive() {
            if let WorldNews::Message { delivery, message } = news {
                missing.retain(|other| *other != message);
                reader.acknowledge(delivery);
            }
        }
        missing.is_empty()
    });
    wait_until(&mut bench, "the handover", || {
        while let Some(news) = receiver.receive() {
            if let ZoneNews::MustArrive { delivery, message } = news {
                assert_eq!(message, handover);
                receiver.acknowledge(delivery);
            }
        }
        sender.receive() == Some(ZoneNews::Acknowledged(ticket))
    });
}

/// `memory.rs` checks what it means.
#[test]
fn a_copy_that_comes_after_two_minutes_is_stored_again() {
    let bench = NatsBench::new();
    let window = tokio::runtime::Runtime::new().unwrap().block_on(async {
        let client = async_nats::connect(&bench.server.address).await.unwrap();
        let stream = async_nats::jetstream::new(client)
            .get_stream("world")
            .await
            .unwrap();
        stream.cached_info().config.duplicate_window
    });
    assert_eq!(window, Duration::from_mins(2));
}
