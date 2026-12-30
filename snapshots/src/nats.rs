//! The store on the key-value store of NATS. Tasks in the background wait for the server, so that callers never do.

use std::{error::Error, fmt, io, time::Duration};

use async_nats::{
    ConnectError, ConnectOptions,
    jetstream::{
        self,
        context::CreateKeyValueError,
        kv::{Config, Entry, Operation, Store as Bucket},
        stream::LastRawMessageErrorKind,
    },
};
use futures_util::StreamExt;
use tokio::{
    runtime::{Builder, Runtime},
    sync::mpsc,
    task::JoinSet,
    time::{sleep, timeout},
};
use worldsim_core::{EntityId, ZoneId};

use crate::{
    Answer, Drawn, Epoch, LEASE_LASTS, Question, RENEW_EVERY, Record, Store, Verdict, drawn, load,
    save, take,
};

/// As for the bus: a dead machine is noticed, and another one is tried, before a server has to stop.
const PING_EVERY: Duration = Duration::from_millis(500);
const CONNECT_WITHIN: Duration = Duration::from_secs(1);
/// Where the last map is, in the bucket of the world.
const MAP: &str = "map";
/// How many entities of a zone are loaded at the same time.
const LOADS_AT_ONCE: usize = 256;
/// How long the reading of a zone waits for the next record.
const SILENCE: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NatsStoreOptions {
    /// How many servers keep each record. Three in production: the store must never forget what it accepted.
    pub copies: usize,
    /// How long to wait for an answer before asking again.
    pub retry_after: Duration,
}

pub struct NatsStore {
    buckets: Buckets,
    /// Of this connection. A program that starts again is another server.
    name: String,
    answers: mpsc::UnboundedReceiver<Answer>,
    sender: mpsc::UnboundedSender<Answer>,
    tasks: JoinSet<()>,
    // After the tasks, so that it outlives them.
    runtime: Runtime,
}

#[derive(Clone)]
struct Buckets {
    entities: Bucket,
    leases: Bucket,
    world: Bucket,
    retry_after: Duration,
}

impl NatsStore {
    /// Waits for a server. Call it at start-up, never in the tick. After that, it reconnects on its own.
    pub fn connect(servers: &[&str], options: NatsStoreOptions) -> Result<Self, NatsStoreError> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(NatsStoreError::Runtime)?;
        let (buckets, name) = runtime.block_on(async {
            let client = ConnectOptions::new()
                .ping_interval(PING_EVERY)
                .connection_timeout(CONNECT_WITHIN)
                .connect(servers)
                .await
                .map_err(NatsStoreError::Connect)?;
            let name = client.new_inbox();
            let context = jetstream::ContextBuilder::new()
                .timeout(options.retry_after)
                .ack_timeout(options.retry_after)
                .build(client);
            let bucket = |name: &str, max_age| {
                context.create_or_update_key_value(Config {
                    bucket: name.to_owned(),
                    history: 1,
                    max_age,
                    // On disk, the leases too: a NATS server that restarted without them would give a zone away while
                    // its server still runs.
                    num_replicas: options.copies,
                    ..Config::default()
                })
            };
            let entities = bucket("entities", Duration::ZERO);
            let entities = entities.await.map_err(NatsStoreError::Bucket)?;
            let leases = bucket("leases", LEASE_LASTS);
            let leases = leases.await.map_err(NatsStoreError::Bucket)?;
            let world = bucket("world", Duration::ZERO);
            let world = world.await.map_err(NatsStoreError::Bucket)?;
            let buckets = Buckets {
                entities,
                leases,
                world,
                retry_after: options.retry_after,
            };
            Ok((buckets, name))
        })?;
        let (sender, answers) = mpsc::unbounded_channel();
        Ok(Self {
            buckets,
            name,
            answers,
            sender,
            tasks: JoinSet::new(),
            runtime,
        })
    }
}

impl NatsStore {
    /// Refuses a store whose entities were saved with another split of the world: some would be in zones that no server
    /// has any more, and never come back. `split` says how the world is split, in any words. Waits for the server, so
    /// call it at start-up only.
    pub fn check_split(&self, split: &str) -> Result<(), NatsStoreError> {
        self.runtime.block_on(async {
            loop {
                if let Ok(entry) = self.buckets.world.entry("split").await {
                    match entry {
                        Some(entry) if entry.value.as_ref() == split.as_bytes() => return Ok(()),
                        Some(entry) => {
                            let of = String::from_utf8_lossy(&entry.value).into_owned();
                            return Err(NatsStoreError::OtherSplit(of));
                        }
                        // Another server may write it first. The next look says what.
                        None => {
                            let value = split.to_owned().into();
                            if self.buckets.world.update("split", value, 0).await.is_ok() {
                                return Ok(());
                            }
                        }
                    }
                }
                sleep(self.buckets.retry_after).await;
            }
        })
    }
}

impl NatsStore {
    /// Draws the first map. It counts at once. Nothing happens if there is one. Waits for the server, so call it at
    /// start-up only.
    pub fn draw_first(&self, map: &[u8]) {
        self.runtime.block_on(async {
            while !matches!(self.buckets.drawn().await, Some(Some(_))) {
                let value = drawn::encode(map, map).into();
                if self.buckets.world.update(MAP, value, 0).await.is_err() {
                    sleep(self.buckets.retry_after).await;
                }
            }
        });
    }
}

impl NatsStore {
    /// One more than any server got before, from 0 on. Some numbers may never be given. Waits for the server, so call it
    /// at start-up only.
    pub fn next_number(&self) -> u32 {
        self.runtime.block_on(async {
            loop {
                if let Ok(entry) = self.buckets.world.entry("servers").await {
                    let (count, revision) = entry.map_or((0, 0), |entry| {
                        let count = entry
                            .value
                            .as_ref()
                            .try_into()
                            .map_or(0, u32::from_le_bytes);
                        (count, entry.revision)
                    });
                    let value = count.wrapping_add(1).to_le_bytes().to_vec().into();
                    let update = self.buckets.world.update("servers", value, revision);
                    if update.await.is_ok() {
                        return count;
                    }
                }
                sleep(self.buckets.retry_after).await;
            }
        })
    }
}

impl Store for NatsStore {
    fn ask(&mut self, question: Question) {
        while self.tasks.try_join_next().is_some() {}
        let (buckets, name) = (self.buckets.clone(), self.name.clone());
        let answers = self.sender.clone();
        self.tasks.spawn_on(
            async move {
                match question {
                    Question::Hold { zone, number } => {
                        // One that hangs is of no use once the next one leaves.
                        let hold = timeout(RENEW_EVERY, buckets.hold(zone, number, &name));
                        if let Ok(Some(answer)) = hold.await {
                            answers.send(answer).ok();
                        }
                    }
                    Question::LoadAll { zone } => buckets.load_all(zone, &answers).await,
                    Question::Take { entity, record } => {
                        answers.send(buckets.take(entity, record).await).ok();
                    }
                    Question::Save { entity, record } => {
                        let written = buckets.write(entity, |stored| save(stored, &record));
                        let done = written.await.is_ok();
                        answers.send(Answer::Saved { entity, done }).ok();
                    }
                    Question::Load { entity, zone } => {
                        answers.send(buckets.load(entity, zone).await).ok();
                    }
                    Question::Draw { after, map, now } => {
                        let done = buckets.draw(after, &map, now).await;
                        answers.send(Answer::Drawn { done }).ok();
                    }
                    Question::Find { entity } => {
                        let zone = buckets.find(entity).await;
                        answers.send(Answer::Found { entity, zone }).ok();
                    }
                }
            },
            self.runtime.handle(),
        );
    }

    fn answer(&mut self) -> Option<Answer> {
        self.answers.try_recv().ok()
    }
}

impl Buckets {
    /// `None` if the server did not answer, or if someone else wrote at the same time.
    async fn hold(&self, zone: ZoneId, number: u64, name: &str) -> Option<Answer> {
        let key = zone.0.to_string();
        let value = name.to_owned().into();
        let held = self.leases.entry(key.as_str()).await.ok()?;
        let revision = match held {
            Some(entry) if entry.value.as_ref() != name.as_bytes() => {
                return Some(Answer::NotHeld { number });
            }
            Some(entry) => entry.revision,
            None => 0,
        };
        self.leases.update(&key, value, revision).await.ok()?;
        // Only the server knows when it wrote it.
        let entry = self.leases.entry(key).await.ok()??;
        let at = since_epoch(entry.created.unix_timestamp_nanos())?;
        if entry.value.as_ref() != name.as_bytes() {
            return None;
        }
        // A server that did not read the map did not renew: it could miss one that counts soon.
        let drawn = self.drawn().await?;
        Some(Answer::Held { number, at, drawn })
    }

    /// The last map. `None` if the server did not answer.
    async fn drawn(&self) -> Option<Option<Drawn>> {
        // Not `entry`: any copy of the store answers that, and one can be behind for as long as it is cut off.
        let subject = format!("{}{MAP}", self.world.prefix);
        let last = self.world.stream.get_last_raw_message_by_subject(&subject);
        match last.await {
            Ok(message) => {
                let at = since_epoch(message.time.unix_timestamp_nanos())?;
                Some(Some(drawn::decode(message.sequence, at, &message.payload)?))
            }
            Err(error) if error.kind() == LastRawMessageErrorKind::NoMessageFound => Some(None),
            Err(_) => None,
        }
    }

    /// Again and again, until the server answers. Whether it wrote it. `false` too if the answer to a write that worked
    /// was lost.
    async fn draw(&self, after: u64, map: &[u8], now: Duration) -> bool {
        loop {
            match self.drawn().await {
                Some(Some(last)) if last.lets_draw(after, now) => {
                    let value = drawn::encode(&last.map, map).into();
                    if self.world.update(MAP, value, after).await.is_ok() {
                        return true;
                    }
                }
                Some(_) => return false,
                None => {}
            }
            sleep(self.retry_after).await;
        }
    }

    async fn take(&self, entity: EntityId, record: Record) -> Answer {
        match self.write(entity, |stored| take(stored, &record)).await {
            Ok(_) => Answer::Taken { entity },
            Err(stored) => Answer::Refused {
                entity,
                zone: stored.as_ref().map_or(record.zone, |stored| stored.zone),
                epoch: stored.map_or(record.epoch, |stored| stored.epoch),
            },
        }
    }

    async fn find(&self, entity: EntityId) -> Option<ZoneId> {
        let key = entity.0.to_string();
        loop {
            if let Ok(entry) = self.entities.entry(key.as_str()).await {
                return Some(decode(&entry?.value)?.zone);
            }
            sleep(self.retry_after).await;
        }
    }

    async fn load(&self, entity: EntityId, zone: ZoneId) -> Answer {
        match self.write(entity, |stored| load(stored, zone)).await {
            Ok(record) => Answer::Loaded { entity, record },
            Err(_) => Answer::NotLoaded { entity },
        }
    }

    /// Reads, decides and writes, again and again until nobody else wrote in between and the server answers. If the
    /// answer to a write is lost, the next read finds that write, and decides from it as `proofs/handover` does. Gives
    /// what it wrote, or what was there if it must not.
    async fn write(
        &self,
        entity: EntityId,
        decide: impl Fn(Option<&Record>) -> Verdict,
    ) -> Result<Record, Option<Record>> {
        let key = entity.0.to_string();
        loop {
            if let Ok(entry) = self.entities.entry(key.as_str()).await {
                let revision = entry.as_ref().map_or(0, |entry| entry.revision);
                let stored = entry.as_ref().and_then(|entry| decode(&entry.value));
                match decide(stored.as_ref()) {
                    Verdict::Write(record) => {
                        let update = self.entities.update(&key, encode(&record).into(), revision);
                        if update.await.is_ok() {
                            return Ok(record);
                        }
                    }
                    Verdict::Refuse => return Err(stored),
                    Verdict::Behind => {}
                }
            }
            sleep(self.retry_after).await;
        }
    }

    async fn load_all(&self, zone: ZoneId, answers: &mpsc::UnboundedSender<Answer>) {
        let mine = loop {
            if let Some(mine) = self.all_of(zone).await {
                break mine;
            }
            sleep(self.retry_after).await;
        };
        futures_util::stream::iter(mine)
            .for_each_concurrent(LOADS_AT_ONCE, |entity| async move {
                let answer = self.load(entity, zone).await;
                if matches!(answer, Answer::Loaded { .. }) {
                    answers.send(answer).ok();
                }
            })
            .await;
        answers.send(Answer::AllLoaded).ok();
    }

    /// Those whose record has this zone. It reads the whole store. `None` if the reading was cut short.
    async fn all_of(&self, zone: ZoneId) -> Option<Vec<EntityId>> {
        // Not `status`: it says what was there when this server connected, and a spare may have waited for hours.
        let state = self.entities.stream.get_info().await.ok()?.state;
        if state.messages == 0 {
            return Some(Vec::new());
        }
        let last = state.last_sequence;
        let mut entries = self.entities.watch_with_history(">").await.ok()?;
        let mut mine = Vec::new();
        loop {
            let entry: Entry = timeout(SILENCE, entries.next()).await.ok()??.ok()?;
            if entry.operation == Operation::Put
                && decode(&entry.value).is_some_and(|record| record.zone == zone)
                && let Ok(entity) = entry.key.parse()
            {
                mine.push(EntityId(entity));
            }
            // One written again meanwhile comes after this one.
            if entry.revision >= last {
                return Some(mine);
            }
        }
    }
}

fn since_epoch(nanoseconds: i128) -> Option<Duration> {
    Some(Duration::from_nanos(u64::try_from(nanoseconds).ok()?))
}

/// The zone, the epoch, then the state.
fn encode(record: &Record) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(12 + record.state.len());
    bytes.extend(record.zone.0.to_le_bytes());
    bytes.extend(record.epoch.0.to_le_bytes());
    bytes.extend(&record.state);
    bytes
}

fn decode(bytes: &[u8]) -> Option<Record> {
    let (zone, rest) = bytes.split_first_chunk()?;
    let (epoch, state) = rest.split_first_chunk()?;
    Some(Record {
        zone: ZoneId(u32::from_le_bytes(*zone)),
        epoch: Epoch(u64::from_le_bytes(*epoch)),
        state: state.to_vec(),
    })
}

#[derive(Debug)]
pub enum NatsStoreError {
    Runtime(io::Error),
    Connect(ConnectError),
    Bucket(CreateKeyValueError),
    /// The store has the entities of a world that was split like this.
    OtherSplit(String),
}

impl fmt::Display for NatsStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Runtime(error) => write!(f, "cannot start the background thread: {error}"),
            Self::Connect(error) => write!(f, "cannot reach the store: {error}"),
            Self::Bucket(error) => write!(f, "cannot open the store: {error}"),
            Self::OtherSplit(of) => write!(f, "the store has the players of another layout: {of}"),
        }
    }
}

impl Error for NatsStoreError {}
