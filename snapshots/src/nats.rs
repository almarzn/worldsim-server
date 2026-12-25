//! The store on the key-value store of NATS. Tasks in the background wait for the server, so that callers never do.

use std::{error::Error, fmt, io, time::Duration};

use async_nats::{
    Client, ConnectError, ConnectOptions,
    connection::State,
    jetstream::{
        self,
        consumer::{AckPolicy, DeliverPolicy, pull},
        context::CreateKeyValueError,
        kv::{self, Store, UpdateErrorKind},
        stream::LastRawMessageErrorKind,
    },
};
use futures_util::StreamExt;
use tokio::{
    runtime::{Builder, Runtime},
    sync::mpsc,
    time::{sleep, timeout},
};
use worldsim_core::EntityId;

use crate::{ANSWER_WITHIN, Answer, Key, Question, SnapshotStore, Stored, Ticket, Version};

const BUCKET: &str = "snapshots";
/// As for the bus: a machine that loses power closes no connection.
const PING_EVERY: Duration = Duration::from_millis(500);
const CONNECT_WITHIN: Duration = Duration::from_secs(1);
/// The records of all entities take longer than one: 15,000 of them, on a server that is busy.
const LIST_WITHIN: Duration = Duration::from_secs(5);
const LISTED_AT_ONCE: usize = 1000;

fn name_of(key: Key) -> String {
    match key {
        Key::Lease(zone) => format!("lease.{}", zone.0),
        Key::Group(group) => format!("group.{}", group.0),
        Key::Entity(entity) => format!("entity.{}", entity.0),
        Key::Connection(entity) => format!("connection.{}", entity.0),
    }
}

/// One program's access to the store on NATS.
pub struct NatsStore {
    client: Client,
    bucket: Store,
    last_ticket: u64,
    answers: mpsc::UnboundedReceiver<(Ticket, Answer)>,
    answer_sender: mpsc::UnboundedSender<(Ticket, Answer)>,
    runtime: Runtime,
}

impl NatsStore {
    /// Waits for a server. Call it at start-up, never in the tick. After that, it reconnects on its own.
    ///
    /// `copies` is how many servers keep each record, for the first program that ever connects. Three in production.
    pub fn connect(servers: &[&str], copies: usize) -> Result<Self, NatsError> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(NatsError::Runtime)?;
        let (client, bucket) = runtime.block_on(async {
            let client = ConnectOptions::new()
                .ping_interval(PING_EVERY)
                .connection_timeout(CONNECT_WITHIN)
                .connect(servers)
                .await
                .map_err(NatsError::Connect)?;
            let jetstream = jetstream::new(client.clone());
            let bucket = match jetstream.get_key_value(BUCKET).await {
                Ok(bucket) => bucket,
                Err(_) => jetstream
                    .create_key_value(kv::Config {
                        bucket: BUCKET.to_owned(),
                        num_replicas: copies,
                        ..Default::default()
                    })
                    .await
                    .map_err(NatsError::Bucket)?,
            };
            Ok((client, bucket))
        })?;
        let (answer_sender, answers) = mpsc::unbounded_channel();
        Ok(Self {
            client,
            bucket,
            last_ticket: 0,
            answers,
            answer_sender,
            runtime,
        })
    }
}

impl SnapshotStore for NatsStore {
    fn ask(&mut self, question: Question) -> Ticket {
        self.last_ticket += 1;
        let ticket = Ticket(self.last_ticket);
        let (client, bucket) = (self.client.clone(), self.bucket.clone());
        let answers = self.answer_sender.clone();
        self.runtime.spawn(async move {
            // Without a connection, the client would keep the question, and send it once nobody waits for it.
            let answer = if client.connection_state() == State::Connected {
                let within = match question {
                    Question::Read(_) | Question::Write { .. } => ANSWER_WITHIN,
                    Question::Entities => LIST_WITHIN,
                };
                timeout(within, ask(&bucket, question)).await.ok().flatten()
            } else {
                None
            };
            if answer.is_none() {
                // Whoever asks again at once must not flood a server that is not there.
                sleep(PAUSE).await;
            }
            // Nobody listens any more when the program stops.
            answers
                .send((ticket, answer.unwrap_or(Answer::Silence)))
                .ok();
        });
        ticket
    }

    fn answer(&mut self) -> Option<(Ticket, Answer)> {
        self.answers.try_recv().ok()
    }
}

const PAUSE: Duration = Duration::from_millis(20);

/// `None` when nobody knows.
async fn ask(bucket: &Store, question: Question) -> Option<Answer> {
    match question {
        Question::Read(key) => {
            // From the server that leads: a copy may be late.
            let subject = format!("{}{}", bucket.prefix, name_of(key));
            match bucket
                .stream
                .get_last_raw_message_by_subject(&subject)
                .await
            {
                Ok(message) => Some(Answer::Found(Some(Stored {
                    version: Version(message.sequence),
                    value: message.payload.into(),
                }))),
                Err(error) if error.kind() == LastRawMessageErrorKind::NoMessageFound => {
                    Some(Answer::Found(None))
                }
                Err(_) => None,
            }
        }
        Question::Write { key, over, value } => {
            // Zero stands for a record that does not exist.
            let over = over.map_or(0, |version| version.0);
            match bucket.update(name_of(key), value.into(), over).await {
                Ok(version) => Some(Answer::Written(Version(version))),
                Err(error) if error.kind() == UpdateErrorKind::WrongLastRevision => {
                    Some(Answer::Refused)
                }
                Err(_) => None,
            }
        }
        Question::Entities => entities(bucket).await.map(Answer::Entities),
    }
}

async fn entities(bucket: &Store) -> Option<Vec<(EntityId, Stored)>> {
    let prefix = format!("{}entity.", bucket.prefix);
    let consumer = bucket
        .stream
        .create_consumer(pull::Config {
            deliver_policy: DeliverPolicy::LastPerSubject,
            ack_policy: AckPolicy::None,
            filter_subject: format!("{prefix}*"),
            ..Default::default()
        })
        .await
        .ok()?;
    let mut found = Vec::new();
    loop {
        let before = found.len();
        // It ends when nothing is left. A record that changes meanwhile comes once more, with its new version.
        let mut batch = consumer
            .fetch()
            .max_messages(LISTED_AT_ONCE)
            .messages()
            .await
            .ok()?;
        while let Some(message) = batch.next().await {
            let message = message.ok()?;
            let version = Version(message.info().ok()?.stream_sequence);
            let Some(id) = message
                .subject
                .strip_prefix(&prefix)
                .and_then(|id| id.parse().ok())
            else {
                continue;
            };
            let value = message.payload.to_vec();
            found.push((EntityId(id), Stored { version, value }));
        }
        if found.len() == before {
            return Some(found);
        }
    }
}

#[derive(Debug)]
pub enum NatsError {
    Runtime(io::Error),
    Connect(ConnectError),
    Bucket(CreateKeyValueError),
}

impl fmt::Display for NatsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Runtime(error) => write!(f, "cannot start the background thread: {error}"),
            Self::Connect(error) => write!(f, "cannot reach NATS: {error}"),
            Self::Bucket(error) => write!(f, "cannot open the bucket `{BUCKET}`: {error}"),
        }
    }
}

impl Error for NatsError {}
