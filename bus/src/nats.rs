//! The bus on NATS. Tasks in the background wait for the server, so that callers never do.

use std::{collections::BTreeMap, error::Error, fmt, io, sync::Arc, time::Duration};

use async_nats::{
    Client, ConnectError, ConnectOptions, Subject,
    connection::State,
    jetstream::{
        self, Context,
        consumer::{AckPolicy, Consumer, DeliverPolicy, pull},
        context::{CreateStreamError, PublishErrorKind},
        message::{Acker, PublishMessage},
        stream,
    },
};
use futures_util::StreamExt;
use time::OffsetDateTime;
use tokio::{
    runtime::{Builder, Handle, Runtime},
    sync::{mpsc, watch},
    task::{AbortHandle, JoinSet},
    time::{sleep, timeout},
};
use worldsim_core::ZoneId;
use worldsim_world_messages::{
    CaughtUp, Delivery, Filter, Ticket, Timestamp, TooLarge, WorldBus, WorldMessage, WorldNews,
};

use crate::{
    Edge, KNOWS_COPIES_FOR, MustArrive, Passing, Place, Reader, ZoneBus, ZoneNews, check_size,
};

const STREAM: &str = "world";
const EVERY_WORLD_SUBJECT: &str = "world.*.*";
/// A machine that loses power closes no connection. The client gives up on it when the third ping is due and none was
/// answered, so after 1.5 s.
const PING_EVERY: Duration = Duration::from_millis(500);
/// The client can then try the dead machine first. With the pings, that makes 2.5 s at most: a zone server stops after
/// 3 s without the store.
const CONNECT_WITHIN: Duration = Duration::from_secs(1);
/// What waits for the program before the background tasks stop reading.
const QUEUE: usize = 1024;
/// How often the server tells a reader without messages that it still knows it. The reader starts again after two
/// silences, for example when the server came back without its disk.
const READER_HEARTBEAT: Duration = Duration::from_secs(1);
/// How long one request for messages lasts. When the machine of a reader loses power, the server goes on sending it
/// messages until its last request ends, and the next reader misses them.
const READER_REQUEST: Duration = Duration::from_secs(2);
/// The server forgets where a zone server was in the stream this long after it is gone.
const FORGET_READER_AFTER: Duration = Duration::from_mins(5);
/// How often to ask the server whether a reader has caught up.
const CATCH_UP_POLL: Duration = Duration::from_millis(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NatsOptions {
    /// How many servers keep each `world` message. Three in production.
    pub copies: usize,
    /// How long the `world` messages are kept. The first program to connect decides.
    pub keep_for: Duration,
    /// How long to wait for an answer before sending again. 500 ms in production.
    pub retry_after: Duration,
    /// How long a reader has to acknowledge a message before it comes again. 5 s in production.
    ///
    /// A module gets 100 messages at once, so each one can take 50 ms. If it is too short, a module that comes back to
    /// a backlog gets each message several times. When a module dies, the next one waits this long for what it held.
    pub answer_within: Duration,
}

/// One program's connection to NATS.
pub struct Nats {
    client: Client,
    context: Context,
    options: NatsOptions,
    runtime: Arc<Runtime>,
}

impl Nats {
    /// Waits for a server. Call it at start-up, never in the tick. After that, it reconnects on its own.
    pub fn connect(servers: &[&str], options: NatsOptions) -> Result<Self, NatsError> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(NatsError::Runtime)?;
        let (client, context) = runtime.block_on(async {
            let client = ConnectOptions::new()
                .ping_interval(PING_EVERY)
                .connection_timeout(CONNECT_WITHIN)
                .connect(servers)
                .await
                .map_err(NatsError::Connect)?;
            let context = jetstream::ContextBuilder::new()
                .timeout(options.retry_after)
                .ack_timeout(options.retry_after)
                .build(client.clone());
            open_stream(&context, options)
                .await
                .map_err(NatsError::Stream)?;
            Ok((client, context))
        })?;
        Ok(Self {
            client,
            context,
            options,
            runtime: Arc::new(runtime),
        })
    }

    pub fn world(&self, reader: Reader, filters: &[Filter]) -> NatsWorldBus {
        let (heard_sender, heard) = mpsc::channel(QUEUE);
        let mut tasks = Tasks::new(&self.runtime);
        let consumer = (!filters.is_empty()).then(|| {
            let (consumer_sender, consumer) = watch::channel(None);
            let config = pull::Config {
                filter_subjects: filter_subjects(filters),
                ack_policy: AckPolicy::Explicit,
                ack_wait: self.options.answer_within,
                max_ack_pending: i64::try_from(reader.most_unanswered()).unwrap_or(i64::MAX),
                ..self.start_of(reader)
            };
            tasks.spawn(read(
                self.context.clone(),
                config,
                self.options,
                consumer_sender,
                heard_sender.clone(),
            ));
            consumer
        });
        let (questions, questions_receiver) = watch::channel(Timestamp::default());
        tasks.spawn(answer_catch_ups(
            self.context.clone(),
            consumer,
            questions_receiver,
            heard_sender.clone(),
        ));
        NatsWorldBus {
            context: self.context.clone(),
            options: self.options,
            last_ticket: 0,
            unanswered: BTreeMap::new(),
            questions,
            heard,
            heard_sender,
            tasks,
        }
    }

    fn start_of(&self, reader: Reader) -> pull::Config {
        match reader {
            Reader::Resume(name) => pull::Config {
                durable_name: Some(name.to_string()),
                deliver_policy: DeliverPolicy::All,
                ..Default::default()
            },
            Reader::Since(since) => pull::Config {
                // With a name, the reader finds its place again after a disconnection.
                name: Some(self.client.new_inbox().replace('.', "-")),
                inactive_threshold: FORGET_READER_AFTER,
                deliver_policy: DeliverPolicy::ByStartTime {
                    start_time: date_of(since),
                },
                ..Default::default()
            },
        }
    }

    pub fn zone(&self, place: Place) -> NatsZoneBus {
        let (heard_sender, heard) = mpsc::channel(QUEUE);
        let (passing, passing_receiver) = mpsc::channel(QUEUE);
        let mut tasks = Tasks::new(&self.runtime);
        tasks.spawn(send_passing(self.client.clone(), passing_receiver));
        tasks.spawn(listen(
            self.client.clone(),
            match place {
                Place::Zone(zone) => format!("edge.*.*.{}", zone.0),
                Place::Coordinator => "control.load.*".to_owned(),
            },
            self.options.retry_after,
            heard_sender.clone(),
        ));
        NatsZoneBus {
            client: self.client.clone(),
            retry_after: self.options.retry_after,
            last_id: 0,
            passing,
            sending: BTreeMap::new(),
            unanswered: BTreeMap::new(),
            heard,
            heard_sender,
            tasks,
        }
    }
}

/// The background tasks of one bus. They stop with it, as they would if the program died.
struct Tasks {
    set: JoinSet<()>,
    // After the tasks, so that it outlives them.
    runtime: Arc<Runtime>,
}

impl Tasks {
    fn new(runtime: &Arc<Runtime>) -> Self {
        Self {
            set: JoinSet::new(),
            runtime: runtime.clone(),
        }
    }

    fn spawn(&mut self, task: impl Future<Output = ()> + Send + 'static) -> AbortHandle {
        while self.set.try_join_next().is_some() {}
        let handle: &Handle = self.runtime.handle();
        self.set.spawn_on(task, handle)
    }
}

pub struct NatsWorldBus {
    context: Context,
    options: NatsOptions,
    last_ticket: u64,
    /// By sequence in the stream. A message that comes again replaces its older copy.
    unanswered: BTreeMap<Delivery, Acker>,
    /// When the program last asked to catch up. A newer question replaces one that the task did not take yet.
    questions: watch::Sender<Timestamp>,
    heard: mpsc::Receiver<WorldHeard>,
    heard_sender: mpsc::Sender<WorldHeard>,
    tasks: Tasks,
}

/// `None` until the server knows the reader.
type KnownConsumer = Option<Consumer<pull::Config>>;

enum WorldHeard {
    Message(Box<jetstream::Message>),
    News(WorldNews),
}

impl NatsWorldBus {
    fn news_of(&mut self, message: jetstream::Message) -> Option<WorldNews> {
        let info = message.info().ok()?;
        let (delivery, stored_at) = (Delivery(info.stream_sequence), time_of(info.published));
        let (message, acker) = message.split();
        let subject = message.subject.as_str();
        Some(
            match WorldMessage::decode(subject, &message.payload, stored_at) {
                Ok(message) => {
                    self.unanswered.insert(delivery, acker);
                    WorldNews::Message { delivery, message }
                }
                Err(reason) => {
                    self.answer(acker);
                    WorldNews::Refused {
                        subject: subject.to_owned(),
                        reason,
                    }
                }
            },
        )
    }

    /// If the answer is lost, the message comes again.
    fn answer(&mut self, acker: Acker) {
        self.tasks.spawn(async move {
            acker.ack().await.ok();
        });
    }
}

impl WorldBus for NatsWorldBus {
    fn publish(&mut self, message: &WorldMessage) -> Result<Ticket, TooLarge> {
        let payload = message.encode();
        check_size(&payload)?;
        self.last_ticket += 1;
        let ticket = Ticket(self.last_ticket);
        let publication = PublishMessage::build()
            .payload(payload.into())
            .message_id(message.key());
        self.tasks.spawn(publish(
            self.context.clone(),
            message.subject(),
            publication,
            self.options,
            self.heard_sender.clone(),
            ticket,
        ));
        Ok(ticket)
    }

    fn receive(&mut self) -> Option<WorldNews> {
        while let Ok(heard) = self.heard.try_recv() {
            let news = match heard {
                WorldHeard::News(news) => Some(news),
                WorldHeard::Message(message) => self.news_of(*message),
            };
            if news.is_some() {
                return news;
            }
        }
        None
    }

    fn acknowledge(&mut self, delivery: Delivery) {
        if let Some(acker) = self.unanswered.remove(&delivery) {
            self.answer(acker);
        }
    }

    fn catch_up(&mut self, now: Timestamp) {
        self.questions.send_replace(now);
    }
}

/// Creates the stream if the server does not have it. That includes a server that came back without its disk.
async fn open_stream(context: &Context, options: NatsOptions) -> Result<(), CreateStreamError> {
    context
        .get_or_create_stream(stream::Config {
            name: STREAM.to_owned(),
            subjects: vec![EVERY_WORLD_SUBJECT.to_owned()],
            max_age: options.keep_for,
            duplicate_window: KNOWS_COPIES_FOR.min(options.keep_for),
            num_replicas: options.copies,
            ..Default::default()
        })
        .await
        .map(|_| ())
}

async fn publish(
    context: Context,
    subject: String,
    message: PublishMessage,
    options: NatsOptions,
    heard: mpsc::Sender<WorldHeard>,
    ticket: Ticket,
) {
    loop {
        if is_connected(&context.client())
            && let Ok(answer) = context.send_publish(subject.clone(), message.clone()).await
        {
            match answer.await {
                Ok(_) => break,
                Err(error) if error.kind() == PublishErrorKind::StreamNotFound => {
                    open_stream(&context, options).await.ok();
                }
                Err(_) => {}
            }
        }
        sleep(options.retry_after).await;
    }
    heard
        .send(WorldHeard::News(WorldNews::Stored(ticket)))
        .await
        .ok();
}

/// Reads until the bus is dropped, and starts again where the server says it stopped after any error.
async fn read(
    context: Context,
    config: pull::Config,
    options: NatsOptions,
    known: watch::Sender<KnownConsumer>,
    heard: mpsc::Sender<WorldHeard>,
) {
    loop {
        if let Ok(consumer) = context
            .create_consumer_on_stream(config.clone(), STREAM)
            .await
        {
            known.send_replace(Some(consumer.clone()));
            if let Ok(mut messages) = consumer
                .stream()
                .heartbeat(READER_HEARTBEAT)
                .expires(READER_REQUEST)
                .messages()
                .await
            {
                while let Some(Ok(message)) = messages.next().await {
                    let message = WorldHeard::Message(Box::new(message));
                    if heard.send(message).await.is_err() {
                        return;
                    }
                }
            }
        } else if is_connected(&context.client()) {
            open_stream(&context, options).await.ok();
        }
        sleep(options.retry_after).await;
    }
}

/// Takes one question at a time. `consumer` is `None` for a bus that reads nothing.
async fn answer_catch_ups(
    context: Context,
    mut consumer: Option<watch::Receiver<KnownConsumer>>,
    mut questions: watch::Receiver<Timestamp>,
    heard: mpsc::Sender<WorldHeard>,
) {
    while questions.changed().await.is_ok() {
        let asked_at = *questions.borrow_and_update();
        if let Some(consumer) = &mut consumer {
            has_read_everything(&context, consumer).await;
        }
        let news = WorldNews::CaughtUp(CaughtUp { asked_at });
        if heard.send(WorldHeard::News(news)).await.is_err() {
            return;
        }
    }
}

/// Waits until the reader has acknowledged everything that the stream holds for it now.
async fn has_read_everything(context: &Context, consumer: &mut watch::Receiver<KnownConsumer>) {
    let client = context.client();
    let held = loop {
        if is_connected(&client)
            && let Ok(stream) = context.get_stream(STREAM).await
        {
            break stream.cached_info().state.last_sequence;
        }
        sleep(CATCH_UP_POLL).await;
    };
    loop {
        let known = consumer.borrow_and_update().clone();
        if is_connected(&client)
            && let Some(known) = known
            && let Ok(info) = known.get_info().await
        {
            let read_everything = info.num_pending == 0 && info.num_ack_pending == 0;
            // The first is never true when messages keep coming.
            if read_everything || info.ack_floor.stream_sequence >= held {
                return;
            }
        }
        sleep(CATCH_UP_POLL).await;
    }
}

/// The server refuses a filter that another one covers.
fn filter_subjects(filters: &[Filter]) -> Vec<String> {
    let mut kept: Vec<&Filter> = Vec::new();
    for filter in filters {
        if !kept.iter().any(|other| other.covers(filter)) {
            kept.retain(|other| !filter.covers(other));
            kept.push(filter);
        }
    }
    kept.into_iter().map(Filter::subject).collect()
}

/// A time that no calendar can hold reads the stream from its start, which loses nothing.
fn date_of(time: Timestamp) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(time.0) * 1_000_000)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

fn time_of(date: OffsetDateTime) -> Timestamp {
    Timestamp(u64::try_from(date.unix_timestamp_nanos() / 1_000_000).unwrap_or(0))
}

pub struct NatsZoneBus {
    client: Client,
    retry_after: Duration,
    last_id: u64,
    passing: mpsc::Sender<(String, Vec<u8>)>,
    sending: BTreeMap<Ticket, AbortHandle>,
    /// Where to answer. All copies of a message share it, so they share a delivery too.
    unanswered: BTreeMap<Delivery, Subject>,
    heard: mpsc::Receiver<ZoneHeard>,
    heard_sender: mpsc::Sender<ZoneHeard>,
    tasks: Tasks,
}

enum ZoneHeard {
    Message(async_nats::Message),
    Acknowledged(Ticket),
}

impl NatsZoneBus {
    fn new_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    /// `None` for a message that no zone bus sends.
    fn news_of(&mut self, message: async_nats::Message) -> Option<ZoneNews> {
        let payload = message.payload.to_vec();
        let parts: Vec<&str> = message.subject.split('.').collect();
        let must_arrive = match *parts.as_slice() {
            ["control", "load", zone] => {
                let zone = ZoneId(zone.parse().ok()?);
                return Some(ZoneNews::Passing(Passing::Load { zone, payload }));
            }
            ["edge", kind, from, to] => {
                let edge = Edge {
                    from: ZoneId(from.parse().ok()?),
                    to: ZoneId(to.parse().ok()?),
                    payload,
                };
                match kind {
                    "state" => return Some(ZoneNews::Passing(Passing::Ghosts(edge))),
                    "lanes" => return Some(ZoneNews::Passing(Passing::Lanes(edge))),
                    "handover" => MustArrive::Handover(edge),
                    "hit" => MustArrive::Hit(edge),
                    "push" => MustArrive::Push(edge),
                    _ => return None,
                }
            }
            _ => return None,
        };
        let answer_to = message.reply?;
        let known = self
            .unanswered
            .iter()
            .find_map(|(&delivery, subject)| (*subject == answer_to).then_some(delivery));
        let delivery = known.unwrap_or_else(|| Delivery(self.new_id()));
        self.unanswered.insert(delivery, answer_to);
        Some(ZoneNews::MustArrive {
            delivery,
            message: must_arrive,
        })
    }
}

impl ZoneBus for NatsZoneBus {
    fn send(&mut self, message: Passing) -> Result<(), TooLarge> {
        check_size(message.payload())?;
        let subject = message.subject();
        let payload = match message {
            Passing::Ghosts(edge) | Passing::Lanes(edge) => edge.payload,
            Passing::Load { payload, .. } => payload,
        };
        // A full queue loses the message, which is harmless.
        self.passing.try_send((subject, payload)).ok();
        Ok(())
    }

    fn send_until_acknowledged(&mut self, message: MustArrive) -> Result<Ticket, TooLarge> {
        check_size(&message.edge().payload)?;
        let ticket = Ticket(self.new_id());
        let task = self.tasks.spawn(insist(
            self.client.clone(),
            message,
            self.retry_after,
            self.heard_sender.clone(),
            ticket,
        ));
        self.sending.insert(ticket, task);
        Ok(ticket)
    }

    fn give_up(&mut self, ticket: Ticket) {
        if let Some(task) = self.sending.remove(&ticket) {
            task.abort();
        }
    }

    fn receive(&mut self) -> Option<ZoneNews> {
        while let Ok(heard) = self.heard.try_recv() {
            let news = match heard {
                ZoneHeard::Message(message) => self.news_of(message),
                // Not there: the sender gave up while the answer was on its way.
                ZoneHeard::Acknowledged(ticket) => self
                    .sending
                    .remove(&ticket)
                    .map(|_| ZoneNews::Acknowledged(ticket)),
            };
            if news.is_some() {
                return news;
            }
        }
        None
    }

    fn acknowledge(&mut self, delivery: Delivery) {
        if let Some(answer_to) = self.unanswered.remove(&delivery) {
            let client = self.client.clone();
            // If the answer is lost, the message comes again.
            self.tasks.spawn(async move {
                client.publish(answer_to, Vec::new().into()).await.ok();
            });
        }
    }
}

/// Without a connection, the client would keep every copy and send them all once it is back.
fn is_connected(client: &Client) -> bool {
    client.connection_state() == State::Connected
}

async fn send_passing(client: Client, mut messages: mpsc::Receiver<(String, Vec<u8>)>) {
    while let Some((subject, payload)) = messages.recv().await {
        if is_connected(&client) {
            client.publish(subject, payload.into()).await.ok();
        }
    }
}

async fn listen(
    client: Client,
    subject: String,
    retry_after: Duration,
    heard: mpsc::Sender<ZoneHeard>,
) {
    loop {
        if let Ok(mut messages) = client.subscribe(subject.clone()).await {
            while let Some(message) = messages.next().await {
                if heard.send(ZoneHeard::Message(message)).await.is_err() {
                    return;
                }
            }
        }
        sleep(retry_after).await;
    }
}

/// Sends until the answer comes. Whichever copy it answers, it comes to the same place.
async fn insist(
    client: Client,
    message: MustArrive,
    retry_after: Duration,
    heard: mpsc::Sender<ZoneHeard>,
    ticket: Ticket,
) {
    let subject = message.subject();
    let answer_to = client.new_inbox();
    let mut answers = loop {
        match client.subscribe(answer_to.clone()).await {
            Ok(answers) => break answers,
            Err(_) => sleep(retry_after).await,
        }
    };
    loop {
        if is_connected(&client) {
            let payload = message.edge().payload.clone().into();
            client
                .publish_with_reply(subject.clone(), answer_to.clone(), payload)
                .await
                .ok();
        }
        // NATS itself answers, with a status, when nobody listens to the subject.
        let answer = async {
            while answers.next().await?.status.is_some() {}
            Some(())
        };
        if let Ok(Some(())) = timeout(retry_after, answer).await {
            break;
        }
    }
    heard.send(ZoneHeard::Acknowledged(ticket)).await.ok();
}

#[derive(Debug)]
pub enum NatsError {
    Runtime(io::Error),
    Connect(ConnectError),
    Stream(CreateStreamError),
}

impl fmt::Display for NatsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Runtime(error) => write!(f, "cannot start the background thread: {error}"),
            Self::Connect(error) => write!(f, "cannot reach NATS: {error}"),
            Self::Stream(error) => write!(f, "cannot open the stream `{STREAM}`: {error}"),
        }
    }
}

impl Error for NatsError {}
