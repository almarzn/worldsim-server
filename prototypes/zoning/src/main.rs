//! Compares zone layouts on identical simulated players.
//!
//! zoning-study run    MAP_DIR OUT.tsv SEEDS SERVERS MARGIN SETTINGS.tsv Alone,Together [SIZES]
//! zoning-study record MAP_DIR OUT_DIR SEED Calm|Wild MARGIN SETTINGS.tsv
//!
//! Every layout sees the same players. `record` uses both handover rules. With SIZES, such as
//! `100,400`, each world runs once per size, and its first fight has that many players.

mod layouts;
mod map;
mod observer;
mod random;
mod world;

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use layouts::{COLUMNS, FAMILIES, Family, Layout, ROWS, Tuning};
use map::Map;
use observer::{Counter, GHOST_COSTS, Observer, RULES, Rule, STEPS_PER_SECOND, WARM_UP};
use world::{Destinations, MOODS, Mood, World};

const SECONDS: usize = 1_200;
const GHOST_EVERY: usize = 2;

#[derive(Clone, Copy)]
struct Entry {
    family: Family,
    tuning: Tuning,
    servers: usize,
    margin: f32,
    rule: Rule,
}

#[derive(Clone, Copy)]
struct Job {
    mood: Mood,
    seed: u64,
    large: usize,
}

fn observers(entries: &[Entry], counter: &Counter, world: &World) -> Vec<Observer> {
    let observer = |e: &Entry| {
        let layout = Layout::new(e.family, e.servers, e.tuning, &counter.census);
        Observer::new(layout, e.rule, e.margin, world)
    };
    entries.iter().map(observer).collect()
}

/// Runs one world once and shows it to every layout. `each` runs after each step.
fn simulate(
    world: &mut World,
    entries: &[Entry],
    ghost_every: usize,
    mut each: impl FnMut(usize, &World, &[Observer], &[bool]),
) -> Vec<Observer> {
    let mut counter = Counter::new(&world.players);
    let mut watching = Vec::new();
    for step in 1..=SECONDS * STEPS_PER_SECOND {
        world.step();
        counter.step(&world.players);
        let whole_second = step % STEPS_PER_SECOND == 0;
        if whole_second {
            counter.second(&world.players, 0.1, 0.02);
        }
        if step == WARM_UP as usize * STEPS_PER_SECOND {
            watching = observers(entries, &counter, world);
        }
        if watching.is_empty() {
            continue;
        }
        if whole_second {
            world.interact();
        }
        let mut switched = Vec::with_capacity(watching.len());
        for observer in &mut watching {
            switched.push(observer.step(world));
            if step % (STEPS_PER_SECOND * ghost_every) == 0 {
                observer.count_ghosts(&world.players);
            }
            if whole_second {
                observer.count_links(&world.links);
                observer.watch_load(&counter.census, world.time);
            }
        }
        each(step, world, &watching, &switched);
    }
    watching
}

fn row(job: Job, entry: &Entry, observer: &Observer) -> String {
    let t = &observer.totals;
    let seconds = SECONDS as f32;
    let mut cells = vec![
        format!("{:?}", job.mood),
        job.seed.to_string(),
        format!("{:?}", entry.family),
        format!("{:?}", entry.rule),
        entry.tuning.border.to_string(),
        entry.tuning.trigger.to_string(),
        entry.servers.to_string(),
        entry.margin.to_string(),
        t.rebalances.to_string(),
    ];
    let numbers = [
        t.ghosts_per_entity(),
        t.rate(t.moved + t.migrated, seconds),
        t.rate(t.moved, seconds),
        t.rate(t.migrated, seconds),
        t.bounced as f32 / (t.moved + t.migrated).max(1) as f32,
        t.peak(1, 0.5),
    ];
    cells.extend(numbers.iter().map(|n| format!("{n:.5}")));
    cells.extend((0..GHOST_COSTS.len()).map(|c| format!("{:.5}", t.peak(c, 0.95))));
    cells.extend(t.links.iter().flatten().map(u64::to_string));
    cells.push(job.large.to_string());
    cells.join("\t")
}

const HEADER: &str = "mood\tseed\tlayout\trule\tborder\ttrigger\tservers\tmargin\trebalances\tghosts\thandovers\tmoved\tmigrated\tbounces\tpeak_median\tpeak_0\tpeak_25\tpeak_50\tpeak_100\tcompanions\tcompanions_cut\tchases\tchases_cut\tshots\tshots_cut\tlarge_fight";

fn compare(map: &Map, out: &str, jobs: &[Job], entries: &[Entry]) {
    let destinations = Destinations::new(map);
    let (next, rows) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let Some(&job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let mut world = World::new(map, &destinations, job.mood, job.seed, job.large);
                    let seen = simulate(&mut world, entries, GHOST_EVERY, |_, _, _, _| {});
                    let mut lines: Vec<String> = entries
                        .iter()
                        .zip(&seen)
                        .map(|(e, o)| row(job, e, o))
                        .collect();
                    rows.lock().expect("rows").append(&mut lines);
                }
            });
        }
    });
    let mut rows = rows.into_inner().expect("rows");
    rows.sort();
    std::fs::write(out, format!("{HEADER}\n{}\n", rows.join("\n"))).expect("write results");
}

fn read_settings(path: &str) -> Vec<(Family, Tuning)> {
    let text = std::fs::read_to_string(path).expect("settings");
    text.lines()
        .map(|line| {
            let parts: Vec<&str> = line.split('\t').collect();
            let family = FAMILIES
                .into_iter()
                .find(|f| format!("{f:?}") == parts[0])
                .expect("a known layout");
            let number = |i: usize| parts[i].parse().expect("a number");
            (
                family,
                Tuning {
                    border: number(1),
                    trigger: number(2),
                },
            )
        })
        .collect()
}

/// Writes positions, owners, ghosts and maps twice per second for the video.
fn record(map: &Map, dir: &Path, job: Job, entries: &[Entry]) {
    let destinations = Destinations::new(map);
    let mut world = World::new(map, &destinations, job.mood, job.seed, job.large);
    std::fs::create_dir_all(dir).expect("output directory");
    let file = |name: &str| BufWriter::new(File::create(dir.join(name)).expect(name));
    let (mut places, mut states, mut maps, mut series) = (
        file("places.bin"),
        file("states.bin"),
        file("maps.bin"),
        file("series.tsv"),
    );
    let (mut groups, mut links, mut grounds) =
        (file("groups.bin"), file("links.bin"), file("grounds.tsv"));
    let roles: Vec<u8> = world.players.iter().map(|p| p.role as u8).collect();
    std::fs::write(dir.join("roles.bin"), roles).expect("roles");
    let mut save_map = |frame: u32, index: usize, observer: &Observer| {
        const FINE: usize = 4;
        maps.write_all(&frame.to_le_bytes()).expect("maps");
        maps.write_all(&(index as u32).to_le_bytes()).expect("maps");
        let side = layouts::CELL / FINE as f32;
        for r in 0..ROWS * FINE {
            let line: Vec<u8> = (0..COLUMNS * FINE)
                .map(|c| {
                    observer.layout.owner((
                        map::WEST + (c as f32 + 0.5) * side,
                        map::SOUTH + (r as f32 + 0.5) * side,
                    ))
                })
                .collect();
            maps.write_all(&line).expect("maps");
        }
    };
    let half = STEPS_PER_SECOND / 2;
    let mut first = true;
    let seen = simulate(&mut world, entries, 1, |step, world, watching, switched| {
        let frame = (step / half) as u32;
        for (i, observer) in watching.iter().enumerate() {
            if first || switched[i] {
                save_map(frame, i, observer);
            }
        }
        first = false;
        if step % half != 0 {
            return;
        }
        for p in &world.players {
            for v in [p.at.0, p.at.1, p.altitude] {
                places.write_all(&(v as i16).to_le_bytes()).expect("places");
            }
        }
        if step % STEPS_PER_SECOND == 0 {
            for p in &world.players {
                groups.write_all(&p.group.to_le_bytes()).expect("groups");
            }
            for &(a, b, link) in &world.links {
                for v in [frame, a as u32, b as u32, link as u32] {
                    links.write_all(&v.to_le_bytes()).expect("links");
                }
            }
            for (i, observer) in watching.iter().enumerate() {
                for g in &observer.grounds {
                    let (x, y) = g.place();
                    writeln!(grounds, "{frame}\t{i}\t{x:.1}\t{y:.1}\t{}", g.server)
                        .expect("grounds");
                }
            }
        }
        for observer in watching {
            let packed: Vec<u8> = observer
                .owners
                .iter()
                .zip(&observer.ghosted)
                .map(|(o, g)| o | (*g as u8) << 7)
                .collect();
            states.write_all(&packed).expect("states");
        }
        for (i, observer) in watching.iter().enumerate() {
            let (ghosts, handovers, peak) = (
                observer.ghosts_now,
                observer.totals.moved + observer.totals.migrated,
                observer.peak_now,
            );
            writeln!(series, "{frame}\t{i}\t{ghosts}\t{handovers}\t{peak:.3}").expect("series");
        }
    });
    let lines: Vec<String> = entries
        .iter()
        .zip(&seen)
        .map(|(e, o)| row(job, e, o))
        .collect();
    std::fs::write(
        dir.join("totals.tsv"),
        format!("{HEADER}\n{}\n", lines.join("\n")),
    )
    .expect("totals");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let entries = |settings, servers, margin: &str, rules: &str| -> Vec<Entry> {
        let margin = margin.parse().expect("a margin in meters");
        let settings = read_settings(settings);
        let with = |rule| {
            let entry = move |&(family, tuning)| Entry {
                family,
                tuning,
                servers,
                margin,
                rule,
            };
            settings.iter().map(entry).collect::<Vec<_>>()
        };
        let named = |rule: &Rule| rules.split(',').any(|name| name == format!("{rule:?}"));
        RULES.into_iter().filter(named).flat_map(with).collect()
    };
    match args[..] {
        [
            "run",
            map,
            out,
            seeds,
            servers,
            margin,
            settings,
            rules,
            ref sizes @ ..,
        ] if sizes.len() < 2 => {
            let entries = entries(
                settings,
                servers.parse().expect("a number of servers"),
                margin,
                rules,
            );
            let seeds = seeds.split(',').map(|s| s.parse().expect("a seed"));
            let jobs: Vec<Job> = seeds
                .flat_map(|seed| MOODS.map(|mood| (mood, seed)))
                .flat_map(|(mood, seed)| {
                    let sizes = sizes.first().unwrap_or(&"0").split(',');
                    sizes.map(move |size| Job {
                        mood,
                        seed,
                        large: size.parse().expect("a size"),
                    })
                })
                .collect();
            compare(&Map::load(Path::new(map)), out, &jobs, &entries);
        }
        ["record", map, out, seed, mood, margin, settings] => {
            let mood = MOODS
                .into_iter()
                .find(|m| format!("{m:?}") == mood)
                .expect("a mood");
            let job = Job {
                mood,
                seed: seed.parse().expect("a seed"),
                large: 0,
            };
            let entries = entries(settings, 16, margin, "Alone,Together");
            record(&Map::load(Path::new(map)), Path::new(out), job, &entries);
        }
        _ => {
            eprintln!("see the first lines of src/main.rs for usage");
            std::process::exit(2);
        }
    }
}
