//! Many players in one process.
//!
//! ```text
//! bots [--gateway 127.0.0.1:7000]... [--count 50] [--seconds 0] [--seed 1] [--radius 80]
//!      [--first-entity 1000] [--per-second 500] [--threads 2] [--every 5]
//! ```
//!
//! `--seconds 0` runs until it is stopped. One line of figures comes every `--every` seconds.

use std::{
    error::Error,
    io::{self, Write},
    net::{SocketAddr, ToSocketAddrs},
    sync::mpsc,
    thread,
    time::Duration,
};

use worldsim_network::Udp;
use worldsim_simulator::{
    bots::{Figures, Settings, Swarm},
    wall::Wall,
};

/// Between two looks at every bot.
const ROUND: Duration = Duration::from_millis(10);

struct Options {
    settings: Settings,
    count: u32,
    seconds: u64,
    threads: u32,
    every: u64,
}

fn options(mut arguments: impl Iterator<Item = String>) -> Result<Options, Box<dyn Error>> {
    let mut options = Options {
        settings: Settings {
            gateways: Vec::new(),
            first_entity: 1000,
            seed: 1,
            radius: 80.0,
            per_second: 500,
        },
        count: 50,
        seconds: 0,
        threads: 2,
        every: 5,
    };
    while let Some(name) = arguments.next() {
        let value = arguments
            .next()
            .ok_or_else(|| format!("{name} needs a value"))?;
        match name.as_str() {
            "--gateway" => options.settings.gateways.push(address(&value)?),
            "--count" => options.count = value.parse()?,
            "--seconds" => options.seconds = value.parse()?,
            "--seed" => options.settings.seed = value.parse()?,
            "--radius" => options.settings.radius = value.parse()?,
            "--first-entity" => options.settings.first_entity = value.parse()?,
            "--per-second" => options.settings.per_second = value.parse()?,
            "--threads" => options.threads = value.parse::<u32>()?.max(1),
            "--every" => options.every = value.parse::<u64>()?.max(1),
            _ => return Err(format!("unknown option {name}, see the top of bots.rs").into()),
        }
    }
    if options.settings.gateways.is_empty() {
        options.settings.gateways.push(address("127.0.0.1:7000")?);
    }
    Ok(options)
}

fn address(text: &str) -> Result<SocketAddr, Box<dyn Error>> {
    Ok(text
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| format!("no address for {text}"))?)
}

fn main() -> Result<(), Box<dyn Error>> {
    let options = options(std::env::args().skip(1))?;
    let any: SocketAddr = match options.settings.gateways.first() {
        Some(SocketAddr::V6(_)) => "[::]:0".parse()?,
        _ => "0.0.0.0:0".parse()?,
    };
    let wall = Wall::start();
    let (report, reports) = mpsc::channel::<Figures>();
    let mut swarms = Vec::new();
    for thread in 0..options.threads {
        let numbers = (thread..options.count).step_by(options.threads as usize);
        let swarm = Swarm::new(&options.settings, numbers, |_| Udp::bind(any))
            .map_err(|error| format!("cannot open a socket, see `ulimit -n`: {error}"))?;
        swarms.push(swarm);
    }
    let (every, seconds) = (Duration::from_secs(options.every), options.seconds);
    let workers: Vec<_> = swarms
        .into_iter()
        .map(|mut swarm| {
            let report = report.clone();
            thread::spawn(move || {
                let mut next = every;
                loop {
                    let start = wall.now();
                    swarm.update(start);
                    let over = seconds > 0 && start >= Duration::from_secs(seconds);
                    if start >= next || over {
                        next += every;
                        if report.send(swarm.figures(start)).is_err() || over {
                            break;
                        }
                    }
                    Wall::pause(ROUND.saturating_sub(wall.now().saturating_sub(start)));
                }
                swarm.leave();
            })
        })
        .collect();
    drop(report);
    let mut out = io::stdout().lock();
    loop {
        let mut figures = Figures::default();
        let mut heard = 0;
        while heard < workers.len() {
            let Ok(part) = reports.recv() else {
                break;
            };
            figures.merge(part);
            heard += 1;
        }
        if heard == 0 {
            break;
        }
        writeln!(out, "bots {:>4.0?}: {figures}", wall.now())?;
    }
    for worker in workers {
        worker.join().map_err(|_| "a thread of bots failed")?;
    }
    Ok(())
}
