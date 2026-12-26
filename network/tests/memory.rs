//! The network in memory goes wrong as asked, the same way each time.

use std::{collections::BTreeMap, net::SocketAddr, time::Duration};

use worldsim_network::{Datagrams, Faults, MemoryNetwork};

const BAD: Faults = Faults {
    lost: 20,
    repeated: 20,
    longest_delay: Duration::from_millis(100),
};

fn address(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

/// 1000 numbered datagrams, one every 10 ms. What arrives, in order.
fn run(seed: u64, faults: Faults) -> Vec<u32> {
    let network = MemoryNetwork::new(seed, faults);
    let mut from = network.socket(address(1));
    let mut to = network.socket(address(2));
    let mut got = Vec::new();
    for step in 0..1100 {
        network.advance(Duration::from_millis(10) * step);
        if step < 1000 {
            from.send(address(2), &step.to_le_bytes());
        }
        while let Some((sender, payload)) = to.receive() {
            assert_eq!(sender, address(1));
            got.push(u32::from_le_bytes(payload.try_into().unwrap_or_default()));
        }
    }
    got
}

#[test]
fn without_faults_everything_arrives_once_in_order() {
    assert_eq!(run(1, Faults::NONE), (0..1000).collect::<Vec<_>>());
}

#[test]
fn with_faults_datagrams_are_lost_repeated_and_overtaken() {
    let got = run(1, BAD);
    let mut times = BTreeMap::new();
    for number in &got {
        *times.entry(number).or_insert(0) += 1;
    }
    let lost = 1000 - times.len();
    let repeated = times.values().filter(|&&count| count == 2).count();
    let overtaken = got.windows(2).filter(|pair| pair[1] < pair[0]).count();
    assert!((150..250).contains(&lost), "{lost}");
    assert!((100..220).contains(&repeated), "{repeated}");
    assert!(overtaken > 100, "{overtaken}");
}

#[test]
fn the_same_seed_gives_the_same_run() {
    assert_eq!(run(7, BAD), run(7, BAD));
    assert_ne!(run(7, BAD), run(8, BAD));
}

#[test]
fn a_dropped_socket_receives_nothing_and_a_new_one_takes_its_address() {
    let network = MemoryNetwork::new(1, Faults::NONE);
    let mut from = network.socket(address(1));
    let old = network.socket(address(2));
    let mut new = network.socket(address(2));
    drop(old);
    from.send(address(2), b"here");
    network.advance(Duration::ZERO);
    assert_eq!(new.receive(), Some((address(1), b"here".to_vec())));
    drop(new);
    from.send(address(2), b"gone");
    network.advance(Duration::ZERO);
    assert_eq!(network.socket(address(2)).receive(), None);
}
