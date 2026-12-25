//! The real sockets, on the loopback.

use worldsim_network::{Datagrams, MAX_DATAGRAM, Udp};

#[test]
fn datagrams_cross_the_loopback_and_long_ones_are_dropped() {
    let any = "127.0.0.1:0".parse().unwrap();
    let mut one = Udp::bind(any).unwrap();
    let mut other = Udp::bind(any).unwrap();
    let to = other.address().unwrap();
    assert_eq!(other.receive(), None);

    // Sent with the plain socket, so that the receiver is what drops it.
    let outsider = std::net::UdpSocket::bind(any).unwrap();
    outsider.send_to(&[1; MAX_DATAGRAM + 1], to).unwrap();
    one.send(to, &[2; MAX_DATAGRAM + 1]);
    one.send(to, &[3; MAX_DATAGRAM]);

    let from = one.address().unwrap();
    let mut got = None;
    for _ in 0..1_000_000 {
        got = other.receive();
        if got.is_some() {
            break;
        }
    }
    assert_eq!(got, Some((from, vec![3; MAX_DATAGRAM])));
    assert_eq!(other.receive(), None);
}

#[test]
fn another_thread_sends_from_the_same_address() {
    let any = "127.0.0.1:0".parse().unwrap();
    let one = Udp::bind(any).unwrap();
    let mut other = Udp::bind(any).unwrap();
    let to = other.address().unwrap();
    let mut second = one.for_another_thread().unwrap();
    std::thread::spawn(move || second.send(to, &[4]))
        .join()
        .unwrap();
    assert_eq!(other.receive(), Some((one.address().unwrap(), vec![4])));
}
