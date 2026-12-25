//! The store in memory, for tests and for the replay bench.

use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    rc::Rc,
    time::Duration,
};

use worldsim_core::EntityId;

use crate::{ANSWER_WITHIN, Answer, Key, Question, SnapshotStore, Stored, Ticket, Version};

/// What goes wrong between a program and the store. It applies to each question, and to each answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Faults {
    /// Out of 100, how many are lost.
    pub lost: u8,
    /// Each takes up to this long. So a write can reach the store after later ones, and after its sender has given up.
    pub longest_delay: Duration,
}

impl Faults {
    pub const NONE: Self = Self {
        lost: 0,
        longest_delay: Duration::ZERO,
    };
}

/// A store that keeps its records in memory. Same seed and same calls, same run (rule 23).
///
/// Nothing moves on its own: [`advance`](Self::advance) delivers what is due.
#[derive(Clone)]
pub struct MemoryStore(Rc<RefCell<Store>>);

struct Store {
    now: Duration,
    faults: Faults,
    random: u64,
    up: bool,
    last_version: u64,
    records: BTreeMap<Key, Stored>,
    last_id: u64,
    /// By the time of arrival, then by order of departure.
    flying: BTreeMap<(Duration, u64), Flying>,
    clients: BTreeMap<u64, Inbox>,
}

enum Flying {
    Question(u64, Ticket, Question),
    Answer(u64, Ticket, Answer),
}

#[derive(Default)]
struct Inbox {
    cut_off: bool,
    /// The questions without an answer, and when each one becomes a silence.
    waiting: BTreeMap<Ticket, Duration>,
    answers: VecDeque<(Ticket, Answer)>,
}

impl MemoryStore {
    pub fn new(seed: u64, faults: Faults) -> Self {
        Self(Rc::new(RefCell::new(Store {
            now: Duration::ZERO,
            faults,
            random: seed,
            up: true,
            last_version: 0,
            records: BTreeMap::new(),
            last_id: 0,
            flying: BTreeMap::new(),
            clients: BTreeMap::new(),
        })))
    }

    /// The access of a new program. Dropping it is how the program dies: what it sent still arrives.
    pub fn client(&self) -> MemoryClient {
        let mut store = self.0.borrow_mut();
        store.last_id += 1;
        let id = store.last_id;
        store.clients.insert(id, Inbox::default());
        MemoryClient {
            store: self.clone(),
            id,
        }
    }

    /// Sets the time, and delivers what is due by then.
    pub fn advance(&self, now: Duration) {
        let mut store = self.0.borrow_mut();
        store.now = now;
        store.deliver();
    }

    /// Down, it answers nobody. It keeps its records.
    pub fn set_up(&self, up: bool) {
        self.0.borrow_mut().up = up;
    }

    pub fn record(&self, key: Key) -> Option<Stored> {
        self.0.borrow().records.get(&key).cloned()
    }
}

impl Store {
    fn next_random(&mut self) -> u64 {
        // `SplitMix64`.
        self.random = self.random.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.random;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    fn fly(&mut self, what: Flying) {
        let client = match &what {
            Flying::Question(client, ..) | Flying::Answer(client, ..) => *client,
        };
        let cut_off = self.clients.get(&client).is_some_and(|inbox| inbox.cut_off);
        if cut_off || self.next_random() % 100 < u64::from(self.faults.lost) {
            return;
        }
        let longest = u64::try_from(self.faults.longest_delay.as_nanos()).unwrap_or(u64::MAX - 1);
        let delay = Duration::from_nanos(self.next_random() % (longest + 1));
        self.last_id += 1;
        self.flying.insert((self.now + delay, self.last_id), what);
    }

    fn deliver(&mut self) {
        while let Some(entry) = self.flying.first_entry() {
            if entry.key().0 > self.now {
                break;
            }
            match entry.remove() {
                Flying::Question(client, ticket, question) => {
                    if self.up {
                        let answer = self.answer(question);
                        self.fly(Flying::Answer(client, ticket, answer));
                    }
                }
                Flying::Answer(client, ticket, answer) => {
                    if let Some(inbox) = self.clients.get_mut(&client)
                        && !inbox.cut_off
                        && inbox.waiting.remove(&ticket).is_some()
                    {
                        inbox.answers.push_back((ticket, answer));
                    }
                }
            }
        }
        let now = self.now;
        for inbox in self.clients.values_mut() {
            let answers = &mut inbox.answers;
            inbox.waiting.retain(|&ticket, &mut until| {
                let waits = now < until;
                if !waits {
                    answers.push_back((ticket, Answer::Silence));
                }
                waits
            });
        }
    }

    fn answer(&mut self, question: Question) -> Answer {
        match question {
            Question::Read(key) => Answer::Found(self.records.get(&key).cloned()),
            Question::Write { key, over, value } => {
                if self.records.get(&key).map(|stored| stored.version) != over {
                    return Answer::Refused;
                }
                self.last_version += 1;
                let version = Version(self.last_version);
                self.records.insert(key, Stored { version, value });
                Answer::Written(version)
            }
            Question::Entities => Answer::Entities(
                self.records
                    .range(Key::Entity(EntityId(0))..=Key::Entity(EntityId(u64::MAX)))
                    .filter_map(|(&key, stored)| match key {
                        Key::Entity(id) => Some((id, stored.clone())),
                        Key::Lease(_) | Key::Group(_) | Key::Connection(_) => None,
                    })
                    .collect(),
            ),
        }
    }
}

pub struct MemoryClient {
    store: MemoryStore,
    id: u64,
}

impl MemoryClient {
    /// A handle to cut this program off from the store, or to connect it again, while someone else owns the client.
    pub fn cable(&self) -> impl Fn(bool) + use<> {
        let (store, id) = (self.store.clone(), self.id);
        move |connected| {
            if let Some(inbox) = store.0.borrow_mut().clients.get_mut(&id) {
                inbox.cut_off = !connected;
            }
        }
    }
}

impl SnapshotStore for MemoryClient {
    fn ask(&mut self, question: Question) -> Ticket {
        let mut store = self.store.0.borrow_mut();
        store.last_id += 1;
        let ticket = Ticket(store.last_id);
        let until = store.now + ANSWER_WITHIN;
        if let Some(inbox) = store.clients.get_mut(&self.id) {
            inbox.waiting.insert(ticket, until);
        }
        store.fly(Flying::Question(self.id, ticket, question));
        // Without a delay, the answer is there at once.
        store.deliver();
        ticket
    }

    fn answer(&mut self) -> Option<(Ticket, Answer)> {
        let mut store = self.store.0.borrow_mut();
        store.clients.get_mut(&self.id)?.answers.pop_front()
    }
}

impl Drop for MemoryClient {
    fn drop(&mut self) {
        self.store.0.borrow_mut().clients.remove(&self.id);
    }
}
