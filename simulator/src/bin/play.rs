//! One player, on a web page served on this machine.
//!
//! ```text
//! play [world] [--gateway 127.0.0.1:7400]... [--listen 127.0.0.1:8080] [--entity 1]
//! ```
//!
//! `world` is the map to draw: the same file as the zone server's. With `--listen 0.0.0.0:8080`, a phone on the
//! same network can open the page too. So can anyone else on it.

use std::{
    error::Error,
    fs,
    io::{self, ErrorKind, Write},
    net::{SocketAddr, TcpListener, ToSocketAddrs, UdpSocket},
    time::Duration,
};

use tungstenite::Message;
use worldsim_core::EntityId;
use worldsim_navigation::{Geometry, World};
use worldsim_network::Udp;
use worldsim_simulator::{
    play::{FromPage, Relay, outline, server},
    wall::Wall,
};

/// Between two looks at the network and at the pages.
const ROUND: Duration = Duration::from_millis(2);
/// The most pages open at once. The oldest one is closed for a new one.
const MOST_PAGES: usize = 8;

struct Options {
    world: Option<String>,
    gateways: Vec<SocketAddr>,
    listen: SocketAddr,
    entity: u64,
}

fn options(mut arguments: impl Iterator<Item = String>) -> Result<Options, Box<dyn Error>> {
    let mut options = Options {
        world: None,
        gateways: Vec::new(),
        listen: "127.0.0.1:8080".parse()?,
        entity: 1,
    };
    while let Some(argument) = arguments.next() {
        if !argument.starts_with("--") {
            options.world = Some(argument);
            continue;
        }
        let value = arguments
            .next()
            .ok_or_else(|| format!("{argument} needs a value"))?;
        match argument.as_str() {
            "--gateway" => options.gateways.push(address(&value)?),
            "--listen" => options.listen = address(&value)?,
            "--entity" => options.entity = value.parse()?,
            _ => return Err(format!("unknown option {argument}, see the top of play.rs").into()),
        }
    }
    if options.gateways.is_empty() {
        options.gateways.push(address("127.0.0.1:7400")?);
    }
    Ok(options)
}

fn address(text: &str) -> Result<SocketAddr, Box<dyn Error>> {
    Ok(text
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| format!("no address for {text}"))?)
}

fn geometry(world: Option<&str>) -> Result<Geometry, Box<dyn Error>> {
    match world {
        Some(path) => Ok(World::read(&fs::read(path)?)?.geometry),
        None => Ok(worldsim_zone_server::test_geometry()?),
    }
}

/// What to type in a browser. Listening everywhere also has the address of this machine on its network.
fn addresses(listening: SocketAddr) -> Vec<String> {
    if !listening.ip().is_unspecified() {
        return vec![listening.to_string()];
    }
    let mut addresses = vec![format!("localhost:{}", listening.port())];
    // Connecting a UDP socket sends nothing: it only picks the address that would.
    let route = UdpSocket::bind("0.0.0.0:0").and_then(|socket| {
        socket.connect("192.0.2.1:9")?;
        socket.local_addr()
    });
    if let Ok(route) = route {
        addresses.push(SocketAddr::new(route.ip(), listening.port()).to_string());
    }
    addresses
}

#[expect(
    clippy::disallowed_methods,
    reason = "the seed of a real client must differ from one run to the next"
)]
fn seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos().try_into().unwrap_or(u64::MAX))
}

fn main() -> Result<(), Box<dyn Error>> {
    let options = options(std::env::args().skip(1))?;
    let map = outline(&geometry(options.world.as_deref())?).encode();
    let any: SocketAddr = match options.gateways.first() {
        Some(SocketAddr::V6(_)) => "[::]:0".parse()?,
        _ => "0.0.0.0:0".parse()?,
    };
    let mut net = Udp::bind(any)?;
    let listener = TcpListener::bind(options.listen)
        .map_err(|error| format!("cannot listen on {}: {error}", options.listen))?;
    let mut out = io::stdout().lock();
    for address in addresses(listener.local_addr()?) {
        writeln!(out, "Ouvrir http://{address}/")?;
    }
    out.flush()?;
    let arrivals = server::serve(listener, map);
    let mut relay = Relay::new(EntityId(options.entity), options.gateways, seed());
    let mut pages = Vec::new();
    let wall = Wall::start();
    loop {
        for page in arrivals.try_iter() {
            if pages.len() == MOST_PAGES {
                pages.remove(0);
            }
            pages.push(page);
        }
        let now = wall.now();
        let open = pages.len();
        pages.retain_mut(|page| {
            loop {
                match page.read() {
                    Ok(Message::Text(text)) => {
                        if let Ok(message) = serde_json::from_str::<FromPage>(&text) {
                            relay.hear(now, message);
                        }
                    }
                    Ok(Message::Close(_)) => break false,
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(error)) if error.kind() == ErrorKind::WouldBlock => {
                        break true;
                    }
                    Err(_) => break false,
                }
            }
        });
        if pages.len() < open {
            relay.stay();
        }
        if let Some(state) = relay.update(now, &mut net) {
            let text = serde_json::to_string(&state)?;
            pages.retain_mut(|page| match page.send(Message::text(text.as_str())) {
                Ok(()) => true,
                // Kept, and sent with the next one.
                Err(tungstenite::Error::Io(error)) => error.kind() == ErrorKind::WouldBlock,
                Err(_) => false,
            });
        }
        Wall::pause(ROUND);
    }
}
