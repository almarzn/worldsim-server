use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    net::SocketAddr,
    rc::Rc,
    time::Duration,
};

use crate::{Datagrams, MAX_DATAGRAM, random::Random};

/// What goes wrong on the way. It applies to every datagram.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Faults {
    /// Out of 100 datagrams, how many are lost.
    pub lost: u8,
    /// Out of 100 datagrams, how many arrive twice.
    pub repeated: u8,
    /// A datagram takes up to this long. Above the time between two sends, datagrams overtake each other.
    pub longest_delay: Duration,
}

impl Faults {
    pub const NONE: Self = Self {
        lost: 0,
        repeated: 0,
        longest_delay: Duration::ZERO,
    };
}

/// A network in memory. Same seed and same calls, same run (rule 23).
///
/// Nothing moves on its own: [`advance`](Self::advance) delivers what is due.
#[derive(Clone)]
pub struct MemoryNetwork(Rc<RefCell<Network>>);

struct Network {
    now: Duration,
    faults: Faults,
    random: Random,
    last_id: u64,
    /// By the time of arrival, then by order of departure.
    flying: BTreeMap<(Duration, u64), Datagram>,
    sockets: BTreeMap<SocketAddr, Inbox>,
}

/// What an open socket has not read yet.
struct Inbox {
    /// The number of the socket that holds the address.
    socket: u64,
    datagrams: VecDeque<(SocketAddr, Vec<u8>)>,
}

#[derive(Clone)]
struct Datagram {
    from: SocketAddr,
    to: SocketAddr,
    payload: Vec<u8>,
}

impl MemoryNetwork {
    pub fn new(seed: u64, faults: Faults) -> Self {
        Self(Rc::new(RefCell::new(Network {
            now: Duration::ZERO,
            faults,
            random: Random(seed),
            last_id: 0,
            flying: BTreeMap::new(),
            sockets: BTreeMap::new(),
        })))
    }

    /// The socket at `address`. It takes the place of an earlier one there. Dropping it is how a program dies.
    pub fn socket(&self, address: SocketAddr) -> MemorySocket {
        let mut network = self.0.borrow_mut();
        network.last_id += 1;
        let id = network.last_id;
        let inbox = Inbox {
            socket: id,
            datagrams: VecDeque::new(),
        };
        network.sockets.insert(address, inbox);
        MemorySocket {
            network: self.clone(),
            address,
            id,
        }
    }

    /// Sets the time, and delivers the datagrams that are due by then.
    pub fn advance(&self, now: Duration) {
        let mut network = self.0.borrow_mut();
        network.now = now;
        while let Some(entry) = network.flying.first_entry() {
            if entry.key().0 > now {
                break;
            }
            let Datagram { from, to, payload } = entry.remove();
            if let Some(inbox) = network.sockets.get_mut(&to) {
                inbox.datagrams.push_back((from, payload));
            }
        }
    }
}

pub struct MemorySocket {
    network: MemoryNetwork,
    address: SocketAddr,
    id: u64,
}

impl Datagrams for MemorySocket {
    fn send(&mut self, to: SocketAddr, payload: &[u8]) {
        if payload.len() > MAX_DATAGRAM {
            return;
        }
        let mut network = self.network.0.borrow_mut();
        let faults = network.faults;
        if network.random.percent(faults.lost) {
            return;
        }
        let copies = if network.random.percent(faults.repeated) {
            2
        } else {
            1
        };
        for _ in 0..copies {
            let due = network.now + network.random.up_to(faults.longest_delay);
            network.last_id += 1;
            let id = network.last_id;
            network.flying.insert(
                (due, id),
                Datagram {
                    from: self.address,
                    to,
                    payload: payload.to_vec(),
                },
            );
        }
    }

    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        let mut network = self.network.0.borrow_mut();
        let inbox = network.sockets.get_mut(&self.address)?;
        if inbox.socket == self.id {
            inbox.datagrams.pop_front()
        } else {
            None
        }
    }
}

impl Drop for MemorySocket {
    fn drop(&mut self) {
        let mut network = self.network.0.borrow_mut();
        if network
            .sockets
            .get(&self.address)
            .is_some_and(|inbox| inbox.socket == self.id)
        {
            network.sockets.remove(&self.address);
        }
    }
}
