//! With real programs, on the real clock and network.

use std::{
    collections::{BTreeMap, btree_map::Entry},
    error::Error,
    fs::File,
    io::{self, Write},
    net::SocketAddr,
    thread,
    time::Duration,
};

use worldsim_network::{Datagrams, ToZone, Udp};
use worldsim_simulator::{
    bench::{Attendance, Crowd, Quality, Recorder, Recording, Report, Truth, Watch},
    wall::Wall,
};

use crate::{Outcome, limits, options::Options, read, save, verdict};

/// Between two looks at the sockets.
const ROUND: Duration = Duration::from_millis(5);
/// Between two pictures.
const PICTURE: Duration = Duration::from_micros(16_667);
/// Between two lines of figures.
const REPORT_EVERY: Duration = Duration::from_secs(5);
/// The players use entities from here on. Far from those of the page and of `bots`.
const FIRST_ENTITY: u64 = 1_000_000;
/// Out of 100. Below this, the server did not get the load that was asked for.
const LEAST_CONNECTED: u64 = 95;
/// The pictures of the end are judged once this has passed.
const AFTERWARDS: Duration = Duration::from_millis(1500);

/// The same address for a socket that talks to `to`.
fn any_for(to: SocketAddr) -> SocketAddr {
    let host = if to.is_ipv6() { "::" } else { "0.0.0.0" };
    host.parse().map_or(to, |host| SocketAddr::new(host, 0))
}

pub(crate) fn record(mut options: Options) -> Outcome {
    let out: String = options.needed("out")?;
    let listen: SocketAddr = options.or("listen", SocketAddr::from(([127, 0, 0, 1], 4200)))?;
    let zone: SocketAddr = options.or("zone", SocketAddr::from(([127, 0, 0, 1], 4100)))?;
    let lasts = options.seconds("seconds", 60)?;
    options.done()?;

    // Now, and not after an hour of recording.
    File::create(&out).map_err(|error| format!("cannot write {out}: {error}"))?;
    let mut gateways = Udp::bind(listen)?;
    // The zone knows a gateway by its address, so each one gets a socket of its own.
    let mut toward_zone: BTreeMap<SocketAddr, Udp> = BTreeMap::new();
    let mut recorder = Recorder::default();
    let wall = Wall::start();
    writeln!(
        io::stdout(),
        "recording for {lasts:.0?}: point the gateways at {listen}"
    )?;
    while wall.now() < lasts {
        let mut quiet = true;
        while let Some((gateway, payload)) = gateways.receive() {
            quiet = false;
            if let Ok(ToZone::Input {
                entity,
                connection,
                sequence,
                wish,
                ..
            }) = ToZone::decode(&payload)
            {
                recorder.hear(wall.now(), entity, (connection.0, sequence.0), wish);
            }
            let socket = match toward_zone.entry(gateway) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(Udp::bind(any_for(zone))?),
            };
            socket.send(zone, &payload);
        }
        for (gateway, socket) in &mut toward_zone {
            while let Some((from, payload)) = socket.receive() {
                quiet = false;
                if from == zone {
                    gateways.send(*gateway, &payload);
                }
            }
        }
        if quiet {
            Wall::pause(Duration::from_micros(200));
        }
    }
    let recording = recorder.finish()?;
    save(&recording, &out)?;
    if recording.events().is_empty() {
        writeln!(io::stdout(), "FAIL: no player came through {listen}")?;
    }
    Ok(!recording.events().is_empty())
}

struct Part {
    report: Report,
    most_connected: usize,
    lost: u64,
    attendance: Attendance,
    /// The longest time between two looks at the sockets.
    slowest_round: Duration,
}

pub(crate) fn play(mut options: Options) -> Outcome {
    let recording = read(&mut options)?;
    let gateways: Vec<SocketAddr> = options.list("gateway", "127.0.0.1:7400")?;
    let link: String = options.or("link", "perfect".to_owned())?;
    let quality = Quality::named(&link).ok_or_else(|| format!("no link is called {link}"))?;
    let lasts = options.seconds("seconds", 60)?;
    let threads: u32 = options.or("threads", 2)?.max(1);
    let watchers: u32 = options.or("watchers", 20)?;
    let limits = limits(&mut options)?;
    options.done()?;

    // The numbers of the ticks come from the time of the system.
    let epoch = Wall::since_unix_epoch()?;
    let wall = Wall::start();
    let parts: Vec<Recording> = (0..threads)
        .map(|index| recording.part(index, threads))
        .collect();
    let results: Vec<Result<Part, String>> = thread::scope(|scope| {
        let workers: Vec<_> = parts
            .iter()
            .enumerate()
            .map(|(index, part)| {
                let watch = Watch {
                    players: watchers,
                    visible: limits.visible,
                };
                let crowd = Crowd::new(part, epoch, gateways.clone(), FIRST_ENTITY, quality, watch);
                let any = gateways.first().copied().map(any_for);
                scope.spawn(move || {
                    let any = any.ok_or("no gateway")?;
                    follow(crowd, wall, epoch, lasts, any, index).map_err(|error| error.to_string())
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|_| Err("a thread failed".into()))
            })
            .collect()
    });

    let mut report = Report::default();
    let (mut most_connected, mut lost, mut slowest_round) = (0, 0, Duration::ZERO);
    let (mut present, mut connected) = (0, 0);
    for part in results {
        let part = part?;
        report.merge(&part.report);
        most_connected += part.most_connected;
        lost += part.lost;
        present += part.attendance.present;
        connected += part.attendance.connected;
        slowest_round = slowest_round.max(part.slowest_round);
    }
    writeln!(
        io::stdout(),
        "{most_connected} connected (each thread at its best), {} in the recording, {lost} sessions lost, slowest round {slowest_round:.0?}",
        recording.most_players(),
    )?;
    if slowest_round > Duration::from_millis(50) {
        writeln!(
            io::stdout(),
            "warning: this machine is too busy for this crowd, so what follows says more about it than about the server"
        )?;
    }
    let served = connected * 100 >= present * LEAST_CONNECTED;
    if !served {
        writeln!(
            io::stdout(),
            "FAIL: players were connected for {}% of the time that they were there, under {LEAST_CONNECTED}%",
            connected * 100 / present.max(1),
        )?;
    }
    let passes = verdict(&link, &report, &limits)?;
    Ok(served && passes)
}

fn follow(
    mut crowd: Crowd<'_, Udp>,
    wall: Wall,
    epoch: Duration,
    lasts: Duration,
    any: SocketAddr,
    index: usize,
) -> Result<Part, Box<dyn Error>> {
    let mut truth = Truth::default();
    let (mut most_connected, mut slowest_round) = (0, Duration::ZERO);
    let (mut next_picture, mut next_report) = (Duration::ZERO, REPORT_EVERY);
    let mut before = wall.now();
    loop {
        let since = wall.now();
        slowest_round = slowest_round.max(since.saturating_sub(before));
        before = since;
        if since >= lasts + AFTERWARDS {
            break;
        }
        crowd.update(epoch + since, || Udp::bind(any))?;
        crowd.tell(&mut truth);
        if since >= next_picture && since < lasts {
            next_picture = (next_picture + PICTURE).max(since);
            crowd.draw(epoch + since);
        }
        crowd.judge(epoch + since, &mut truth);
        most_connected = most_connected.max(crowd.connected());
        if since >= next_report {
            next_report += REPORT_EVERY;
            writeln!(
                io::stdout(),
                "{since:>4.0?} thread {index}: {} of {} connected",
                crowd.connected(),
                crowd.present(),
            )?;
        }
        Wall::pause(ROUND.saturating_sub(wall.now().saturating_sub(since)));
    }
    Ok(Part {
        lost: crowd.lost(),
        attendance: crowd.attendance(),
        report: crowd.report(epoch + wall.now(), &truth),
        most_connected,
        slowest_round,
    })
}
