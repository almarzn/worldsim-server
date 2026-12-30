//! Measures the server under a crowd that can be recorded and played again. `USAGE` lists the commands.

mod bus;
mod live;
mod options;

use std::{
    error::Error,
    fs::File,
    io::{self, BufReader, BufWriter, Write},
    process::ExitCode,
    thread,
    time::Duration,
};

use options::Options;
use worldsim_core::Tick;
use worldsim_simulator::{
    bench::{
        Course, Drive, Limits, Pattern, Quality, Recording, Report, Scene, Watch, open_ground,
        probes, replay_zone,
    },
    wall::Wall,
};
use worldsim_zone_server::{Body, Simulation, load_world};

const USAGE: &str = "\
bench COMMAND [--OPTION VALUE]..., times in seconds

  pattern  make up a crowd
           --out FILE [--players 1000] [--seconds 60] [--stays 300] [--radius 80] [--drift 0] [--seed 1]
  record   stand between a gateway and a zone server, and record the crowd
           --out FILE [--listen 127.0.0.1:4200] [--zone 127.0.0.1:4100] [--seconds 60]
  netcode  look at the screens of simulated players, on a simulated clock and network
           [--recording FILE, or --speeds 0,4,30,100] [--scale 1] [--link all] [--watchers 20] [--seconds 30]
           [--seed 1] and LIMITS
  drive    drive around with the physics engine of a game in each client, on a simulated clock and network
           [--course all: flat, hills, bumps, jumps, swerves, walls or crashes] [--link all] [--drivers 8]
           [--traffic 0] [--seconds 60] [--seed 1]
  zone     play a crowd to one zone server, as fast as it can, and time its ticks
           --recording FILE [--scale 1] [--world test] [--runs 5] [--threads, all cores]
  live     play a crowd to running gateways, in real time
           --recording FILE [--scale 1] [--gateway 127.0.0.1:7400] [--link perfect] [--watchers 20]
           [--seconds 60] [--threads 2] and LIMITS
  bus      load a NATS server as the zones of a world would
           [--nats 127.0.0.1:4222] [--players 10000] [--zones 16] [--scales 0.5,1,2] [--seconds 10]

LIMITS     [--visible 0.25] a jump of this many meters can be seen
           [--jump-p99 0.05] 99% of the pictures jump by less, in meters
           [--jumps-per-minute 1] visible jumps, for each entity on screen
           [--freeze 0.3] nobody who moves stands still on screen for longer
           [--silence 0.5] nobody goes without a newer state for longer
           [--answer 0.5] no input takes longer to count, as the player finds out
           [--missing 1] out of 100 players within 50 m, those who are not on screen
           The command fails when a limit is passed.
A scale of 0.5 plays half of the crowd. LINK is perfect, fiber, wifi, mobile, poor, narrow, or all of them in turn.";

type Outcome = Result<bool, Box<dyn Error>>;

/// The body that the zone server gives a player.
const TOP_SPEED: f32 = 4.0;

/// On a quiet machine, the same work takes the same time within less than this factor.
const UNSTEADY: f64 = 2.0;

fn body(top_speed: f32) -> Result<Body, Box<dyn Error>> {
    Body::new(0.4, 1.8, top_speed)
        .ok_or_else(|| format!("no body can go at {top_speed} m/s").into())
}

fn read(options: &mut Options) -> Result<Recording, Box<dyn Error>> {
    let path: String = options.needed("recording")?;
    let file = File::open(&path).map_err(|error| format!("cannot open {path}: {error}"))?;
    let recording = Recording::read(BufReader::new(file))?;
    Ok(recording.scaled(options.or("scale", 1.0)?))
}

fn save(recording: &Recording, path: &str) -> io::Result<()> {
    let mut file = BufWriter::new(File::create(path)?);
    recording.write(&mut file)?;
    file.flush()?;
    writeln!(
        io::stdout(),
        "{path}: {} events over {:.0?}, {} players at most",
        recording.events().len(),
        recording.duration(),
        recording.most_players(),
    )
}

fn limits(options: &mut Options) -> Result<Limits, Box<dyn Error>> {
    let starting = Limits::default();
    Ok(Limits {
        visible: options.or("visible", starting.visible)?,
        jump_p99: options.or("jump-p99", starting.jump_p99)?,
        jumps_per_minute: options.or("jumps-per-minute", starting.jumps_per_minute)?,
        freeze: options.or("freeze", starting.freeze)?,
        silence: options.or("silence", starting.silence)?,
        answer: options.or("answer", starting.answer)?,
        missing: options.or("missing", starting.missing)?,
    })
}

fn verdict(name: &str, report: &Report, limits: &Limits) -> io::Result<bool> {
    let passes = report.passes(limits);
    let word = if passes { "pass" } else { "FAIL" };
    writeln!(io::stdout(), "{name}: {word}\n{report}")?;
    Ok(passes)
}

fn pattern(mut options: Options) -> Outcome {
    let out: String = options.needed("out")?;
    let lasts = options.seconds("seconds", 60)?;
    let pattern = Pattern {
        players: options.or("players", 1000)?,
        lasts,
        arrive_within: (lasts / 4).min(Duration::from_secs(10)),
        stays: Duration::from_secs(options.or("stays", 300)?),
        radius: options.or("radius", 80.0)?,
        drift: options.or("drift", 0.0)?,
        top_speed: TOP_SPEED,
        seed: options.or("seed", 1)?,
    };
    options.done()?;
    save(&pattern.recording()?, &out)?;
    Ok(true)
}

fn links(options: &mut Options) -> Result<Vec<(&'static str, Quality)>, Box<dyn Error>> {
    let link: String = options.or("link", "all".to_owned())?;
    let mut links = Quality::NAMED.to_vec();
    links.retain(|(name, _)| link == "all" || link == *name);
    if links.is_empty() {
        return Err(format!("no link is called {link}").into());
    }
    Ok(links)
}

fn drive(mut options: Options) -> Outcome {
    let name: String = options.or("course", "all".to_owned())?;
    let mut courses = Course::NAMED.to_vec();
    courses.retain(|(course, _)| name == "all" || name == *course);
    if courses.is_empty() {
        return Err(format!("no course is called {name}").into());
    }
    let links = links(&mut options)?;
    let drivers = options.or("drivers", 8)?;
    let traffic = options.or("traffic", 0)?;
    let seconds = options.seconds("seconds", 60)?.as_secs();
    let seed = options.or("seed", 1)?;
    options.done()?;
    let wall = Wall::start();
    for (course, link) in courses
        .iter()
        .flat_map(|course| links.iter().map(move |link| (course, link)))
    {
        let drive = Drive {
            course: course.1,
            quality: link.1,
            drivers,
            traffic,
            seconds,
            seed,
        };
        let (driven, times) = drive.run(|| wall.now())?;
        write!(io::stdout(), "{} on {}\n{driven}", course.0, link.0)?;
        if let Some(times) = times {
            writeln!(io::stdout(), "  ticks: {times}")?;
        }
    }
    Ok(true)
}

fn netcode(mut options: Options) -> Outcome {
    let lasts = options.seconds("seconds", 30)?;
    let (recording, top_speed) = if options.has("recording") {
        (read(&mut options)?, TOP_SPEED)
    } else {
        let speeds: Vec<f32> = options.list("speeds", "0,4,30,100")?;
        let top_speed = speeds.iter().copied().fold(TOP_SPEED, f32::max);
        // Five of each, so that no speed depends on one direction.
        let speeds = speeds.repeat(5);
        (probes(&speeds, top_speed, 100.0, lasts)?, top_speed)
    };
    let links = links(&mut options)?;
    let limits = limits(&mut options)?;
    let watch = Watch {
        players: options.or("watchers", 20)?,
        visible: limits.visible,
    };
    let seed = options.or("seed", 1)?;
    options.done()?;
    let mut all_pass = true;
    for (name, quality) in links {
        let scene = Scene {
            recording: &recording,
            quality,
            watch,
            body: body(top_speed)?,
            seconds: lasts.as_secs(),
            seed,
        };
        all_pass &= verdict(name, &scene.run(open_ground()), &limits)?;
    }
    Ok(all_pass)
}

fn zone(mut options: Options) -> Outcome {
    let recording = read(&mut options)?;
    let world: String = options.or("world", "test".to_owned())?;
    let runs: usize = options.or("runs", 5)?;
    let threads = options.or("threads", thread::available_parallelism()?)?;
    options.done()?;
    let wall = Wall::start();
    let mut replays = Vec::new();
    let mut unsteady = 1.0_f64;
    for run in 1..=runs.max(1) {
        unsteady = unsteady.max(wall.unsteadiness());
        let world = load_world(&world, body(TOP_SPEED)?)?;
        let simulation = Simulation::new(world, body(TOP_SPEED)?, Tick(0)).on_threads(threads)?;
        let replayed =
            replay_zone(&recording, simulation, || wall.now()).ok_or("the recording is empty")?;
        writeln!(
            io::stdout(),
            "run {run}: {}, {} entities at most, fingerprint {:016x}",
            replayed.times,
            replayed.most_entities,
            replayed.fingerprint,
        )?;
        replays.push(replayed);
    }
    let same = replays
        .windows(2)
        .all(|two| two[0].fingerprint == two[1].fingerprint);
    replays.sort_by_key(|replayed| replayed.times.high);
    let (Some(low), Some(high)) = (replays.first(), replays.last()) else {
        return Ok(false);
    };
    writeln!(
        io::stdout(),
        "median run: 99% of ticks within {:.2?}, from {:.2?} to {:.2?} over the runs",
        replays[replays.len() / 2].times.high,
        low.times.high,
        high.times.high,
    )?;
    if unsteady > UNSTEADY {
        writeln!(
            io::stdout(),
            "warning: this machine is too busy: the same work took {unsteady:.1} times as long at times"
        )?;
    }
    if !same {
        writeln!(
            io::stdout(),
            "FAIL: the same recording did not give the same world"
        )?;
    }
    Ok(same)
}

fn run() -> Outcome {
    let mut arguments = std::env::args().skip(1);
    let command = arguments.next().ok_or(USAGE)?;
    let options = Options::read(arguments)?;
    match command.as_str() {
        "pattern" => pattern(options),
        "record" => live::record(options),
        "netcode" => netcode(options),
        "drive" => drive(options),
        "zone" => zone(options),
        "live" => live::play(options),
        "bus" => bus::load(options),
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            writeln!(io::stderr(), "{error}").ok();
            ExitCode::from(2)
        }
    }
}
