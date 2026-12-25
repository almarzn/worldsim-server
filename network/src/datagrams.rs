use std::{
    io::{self, ErrorKind},
    net::{SocketAddr, UdpSocket},
};

use crate::MAX_DATAGRAM;

/// Datagrams between programs. No call waits (rule 9). A datagram may be lost, repeated, late or overtaken.
pub trait Datagrams {
    /// A payload longer than [`MAX_DATAGRAM`] is dropped.
    fn send(&mut self, to: SocketAddr, payload: &[u8]);

    /// The next datagram that has arrived, with its sender. `None` if there is none yet.
    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)>;

    /// The same socket for one more thread, so that several can send at once. `None` if only one thread may send, as on
    /// a network where the order of all datagrams must be the same in each run (rule 23).
    fn for_another_thread(&self) -> Option<Box<dyn Datagrams + Send>> {
        None
    }
}

/// The real network.
#[derive(Debug)]
pub struct Udp(UdpSocket);

impl Udp {
    pub fn bind(address: SocketAddr) -> io::Result<Self> {
        let socket = UdpSocket::bind(address)?;
        socket.set_nonblocking(true)?;
        Ok(Self(socket))
    }

    pub fn address(&self) -> io::Result<SocketAddr> {
        self.0.local_addr()
    }
}

/// How many unusable datagrams or errors one call to [`Udp::receive`] goes past before it gives up for now.
const SKIPPED: usize = 64;

impl Datagrams for Udp {
    fn send(&mut self, to: SocketAddr, payload: &[u8]) {
        if payload.len() <= MAX_DATAGRAM {
            // A datagram that cannot leave is a lost datagram.
            self.0.send_to(payload, to).ok();
        }
    }

    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        // One byte more, to tell a datagram that is too long from one that just fits.
        let mut buffer = [0; MAX_DATAGRAM + 1];
        for _ in 0..SKIPPED {
            match self.0.recv_from(&mut buffer) {
                Ok((length, from)) if length <= MAX_DATAGRAM => {
                    return Some((from, buffer[..length].to_vec()));
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => return None,
                // Too long, or an error about one earlier datagram.
                Ok(_) | Err(_) => {}
            }
        }
        None
    }

    fn for_another_thread(&self) -> Option<Box<dyn Datagrams + Send>> {
        let socket = self.0.try_clone().ok()?;
        Some(Box::new(Self(socket)))
    }
}
