use std::{
    fmt,
    io::{self, ErrorKind},
    net::{SocketAddr, UdpSocket},
};

use socket2::SockRef;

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

/// What a socket asks the system to hold of the datagrams that nobody has read yet, and of those that have not left, in
/// bytes. A zone with 10,000 entities sends 228 datagrams at once, and Linux holds 92 if nobody asks for more. This is
/// 16 such bursts.
const ROOM: usize = 4 << 20;

/// The system holds less for a socket than a burst of states needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmallBuffers {
    pub receive: usize,
    pub send: usize,
}

impl fmt::Display for SmallBuffers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { receive, send } = self;
        write!(
            f,
            "the system holds {receive} bytes to receive and {send} to send for this socket, less than {ROOM}, so \
             part of a burst of states can be lost. To change it on Linux: \
             sysctl -w net.core.rmem_max={ROOM} net.core.wmem_max={ROOM}"
        )
    }
}

/// Asks the system to hold 4 MiB each way for `socket`. If it gives less, that is what comes back, for the program to
/// say at start-up.
pub fn ask_for_room(socket: &UdpSocket) -> io::Result<Option<SmallBuffers>> {
    ask_for(ROOM, socket)
}

fn ask_for(room: usize, socket: &UdpSocket) -> io::Result<Option<SmallBuffers>> {
    // Linux counts its own overhead, and says twice what it gives.
    let said = if cfg!(target_os = "linux") { 2 } else { 1 };
    let socket = SockRef::from(socket);
    // Too much is an error on some systems. What counts is what the socket has in the end.
    socket.set_recv_buffer_size(room).ok();
    socket.set_send_buffer_size(room).ok();
    let given = SmallBuffers {
        receive: socket.recv_buffer_size()? / said,
        send: socket.send_buffer_size()? / said,
    };
    Ok((given.receive < room || given.send < room).then_some(given))
}

/// Sends a datagram from a socket that waits when it reads, but never waits to send it: with no room left, the datagram
/// is lost.
pub fn send_at_once(socket: &UdpSocket, to: SocketAddr, payload: &[u8]) -> io::Result<()> {
    #[cfg(unix)]
    SockRef::from(socket).send_to_with_flags(payload, &to.into(), libc::MSG_DONTWAIT)?;
    #[cfg(not(unix))]
    socket.send_to(payload, to)?;
    Ok(())
}

/// The real network.
#[derive(Debug)]
pub struct Udp {
    socket: UdpSocket,
    small_buffers: Option<SmallBuffers>,
}

impl Udp {
    pub fn bind(address: SocketAddr) -> io::Result<Self> {
        let socket = UdpSocket::bind(address)?;
        socket.set_nonblocking(true)?;
        Ok(Self {
            small_buffers: ask_for_room(&socket)?,
            socket,
        })
    }

    pub fn address(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// What the system gave, if it is less than a burst of states needs. A program says so at start-up.
    pub fn small_buffers(&self) -> Option<SmallBuffers> {
        self.small_buffers
    }
}

/// How many unusable datagrams or errors one call to [`Udp::receive`] goes past before it gives up for now.
const SKIPPED: usize = 64;

impl Datagrams for Udp {
    fn send(&mut self, to: SocketAddr, payload: &[u8]) {
        if payload.len() <= MAX_DATAGRAM {
            // A datagram that cannot leave is a lost datagram.
            self.socket.send_to(payload, to).ok();
        }
    }

    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        // One byte more, to tell a datagram that is too long from one that just fits.
        let mut buffer = [0; MAX_DATAGRAM + 1];
        for _ in 0..SKIPPED {
            match self.socket.recv_from(&mut buffer) {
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
        Some(Box::new(Self {
            socket: self.socket.try_clone().ok()?,
            small_buffers: self.small_buffers,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_that_gives_enough_is_left_alone() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        assert_eq!(ask_for(4096, &socket).unwrap(), None);
    }

    // Windows says that it gives whatever a program asks for.
    #[cfg(not(windows))]
    #[test]
    fn a_system_that_gives_less_is_found_out() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let given = ask_for(1 << 30, &socket).unwrap();
        let said = given.expect("no system gives 1 GiB").to_string();
        assert!(said.contains("net.core.rmem_max=4194304"), "{said}");
    }
}
