//! Imports the real map, and measures paths and rays on it.
//!
//! ```text
//! map import <extract.osm.pbf> <out.map> [west south east north]
//! map prepare <in.map> <out.world>
//! map measure <in.world>
//! map compare <in.world>
//! map ask <in.world>
//! ```
//!
//! `import` writes a world file without a navigation mesh, and `prepare` adds it, which takes
//! minutes on the whole city. The last three take either file, and build the mesh if it is missing.
//!
//! `ask` reads one question per line, `path <x> <y> <x> <y>` or `ray <x> <y> <z> <x> <y> <z>`, in
//! meters from the origin of the map. It repeats each one before its answer.

use std::{
    error::Error,
    fs,
    io::{self, Write},
    time::{Duration, Instant},
};

use worldsim_core::Vec3;
use worldsim_navigation::{
    Agent, Ball, BruteForceCollisions, Collisions, Geometry, GridPaths, Hit, Lanes, Navmesh, Paths,
    World,
};
use worldsim_simulator::map::{self, Area, MONTPELLIER};

const PEDESTRIAN: Agent = Agent {
    radius: 0.4,
    height: 1.8,
    step: 0.4,
    slope: std::f32::consts::FRAC_PI_4,
};

type Outcome = Result<(), Box<dyn Error>>;

fn main() -> Outcome {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let mut out = io::stdout().lock();
    match arguments[..] {
        ["import", extract, map] => import(&mut out, extract, map, MONTPELLIER),
        ["import", extract, map, ref corners @ ..] if corners.len() == 4 => {
            let [west, south, east, north] = numbers(corners)?;
            let area = Area {
                west,
                south,
                east,
                north,
            };
            import(&mut out, extract, map, area)
        }
        ["prepare", map, world] => prepare(&mut out, map, world),
        ["measure", world] => measure(&mut out, world),
        ["compare", world] => compare(&mut out, read(world)?),
        ["ask", world] => ask(&mut out, read(world)?),
        _ => Err(
            "usage: map import | prepare | measure | compare | ask, see the top of this file"
                .into(),
        ),
    }
}

fn numbers<T, const N: usize>(texts: &[&str]) -> Result<[T; N], Box<dyn Error>>
where
    T: std::str::FromStr<Err: Error + 'static> + Default + Copy,
{
    let mut numbers = [T::default(); N];
    for (number, text) in numbers.iter_mut().zip(texts) {
        *number = text.parse()?;
    }
    Ok(numbers)
}

#[expect(
    clippy::disallowed_methods,
    reason = "a measurement needs the real clock, and nothing here runs on the replay bench"
)]
fn now() -> Instant {
    Instant::now()
}

fn read(path: &str) -> Result<World, Box<dyn Error>> {
    Ok(World::read(&fs::read(path)?)?)
}

/// Writes beside the file and then renames, so that a zone server never reads half of one.
fn write(path: &str, geometry: &Geometry, lanes: &Lanes, navmesh: Option<&Navmesh>) -> Outcome {
    let partial = format!("{path}.partial");
    fs::write(
        &partial,
        World::write(map::NOTICE, geometry, lanes, navmesh)?,
    )?;
    fs::rename(partial, path)?;
    Ok(())
}

/// The mesh of the file, or one built now.
fn mesh_of(navmesh: Option<Navmesh>, geometry: &Geometry) -> Result<Navmesh, Box<dyn Error>> {
    Ok(match navmesh {
        Some(navmesh) => navmesh,
        None => Navmesh::new(geometry, &PEDESTRIAN)?,
    })
}

fn import(out: &mut impl Write, extract: &str, path: &str, area: Area) -> Outcome {
    let start = now();
    let import = map::import(extract.as_ref(), area)?;
    write(path, &import.geometry, &import.lanes, None)?;
    let meters: f64 = import
        .lanes
        .iter()
        .map(|lane| f64::from(lane.length()))
        .sum();
    writeln!(
        out,
        "{} buildings, {} walls, {} water areas, {} bridges, {} broken shapes left out, {} lanes over {:.0} km, \
         in {:.1?}\n",
        import.buildings,
        import.walls,
        import.water,
        import.bridges,
        import.broken,
        import.lanes.len(),
        meters / 1_000.0,
        start.elapsed()
    )?;
    write!(out, "{}", map::NOTICE)?;
    Ok(())
}

fn prepare(out: &mut impl Write, map: &str, path: &str) -> Outcome {
    let start = now();
    let world = read(map)?;
    let navmesh = Navmesh::new(&world.geometry, &PEDESTRIAN)?;
    write(path, &world.geometry, &world.lanes, Some(&navmesh))?;
    writeln!(
        out,
        "{} polygons in {} tiles, {} MB, in {:.1?}",
        navmesh.polygon_count(),
        navmesh.tile_count(),
        fs::metadata(path)?.len() / 1_000_000,
        start.elapsed()
    )?;
    Ok(())
}

fn measure(out: &mut impl Write, path: &str) -> Outcome {
    let start = now();
    let file = fs::read(path)?;
    let in_memory = start.elapsed();
    let world = World::read(&file)?;
    writeln!(
        out,
        "world: {} MB, loaded in {:.2?}, of which {in_memory:.2?} to read the file",
        file.len() / 1_000_000,
        start.elapsed(),
    )?;
    drop(file);
    writeln!(
        out,
        "collisions: {} MB, {} obstacles",
        world.collisions.memory() / 1_000_000,
        world.geometry.obstacles.len()
    )?;
    let start = now();
    let prepared = world.navmesh.is_some();
    let navmesh = mesh_of(world.navmesh, &world.geometry)?;
    if !prepared {
        writeln!(
            out,
            "navigation mesh: built in {:.2?} with {} threads",
            start.elapsed(),
            std::thread::available_parallelism()?,
        )?;
    }
    writeln!(
        out,
        "navigation mesh: {} MB, {} polygons, {} tiles",
        navmesh.memory() / 1_000_000,
        navmesh.polygon_count(),
        navmesh.tile_count()
    )?;
    let collisions = world.collisions;

    let walkable = |point| navmesh.path(point, point).is_ok();
    for meters in [30.0, 300.0, 3_000.0, 7_000.0] {
        let mut random = Random(1);
        let ends: Vec<_> = std::iter::repeat_with(|| random.ends(meters, 0.0))
            .take(100_000)
            .filter(|&(from, to)| walkable(from) && walkable(to))
            .take(1_000)
            .collect();
        if ends.is_empty() {
            writeln!(out, "path over {meters} m: none fits in this area")?;
            continue;
        }
        let (mut points, mut refused) = (0, 0);
        let times = time(
            &ends,
            |&(from, to)| navmesh.path(from, to),
            |path| match path {
                Ok(path) => points += path.len(),
                Err(_) => refused += 1,
            },
        );
        writeln!(
            out,
            "path over {meters} m: {}, {points} points, {refused} unreachable",
            spread(times)
        )?;
    }
    for meters in [30.0, 300.0] {
        let mut random = Random(2);
        let ends: Vec<_> = (0..20_000).map(|_| random.ends(meters, 1.5)).collect();
        let mut hits = 0;
        let times = time(
            &ends,
            |&(from, to)| collisions.first_hit(from, to),
            |hit| hits += usize::from(hit.is_some()),
        );
        writeln!(out, "ray over {meters} m: {}, {hits} hits", spread(times))?;
    }
    let mut random = Random(3);
    let balls: Vec<_> = (0..20_000)
        .map(|_| Ball {
            center: random.ends(0.0, 1.0).0,
            radius: PEDESTRIAN.radius,
        })
        .collect();
    let mut touches = 0;
    let times = time(
        &balls,
        |&ball| collisions.contacts(ball),
        |contacts| touches += contacts.len(),
    );
    writeln!(
        out,
        "contacts of a body: {}, {touches} contacts",
        spread(times)
    )?;
    Ok(())
}

/// Answers the questions of the standard input.
fn ask(out: &mut impl Write, loaded: World) -> Outcome {
    let navmesh = mesh_of(loaded.navmesh, &loaded.geometry)?;
    let world = loaded.collisions;
    for line in io::stdin().lines() {
        let line = line?;
        let words: Vec<&str> = line.split_whitespace().collect();
        write!(out, "{line} |")?;
        match words[..] {
            ["path", ref ends @ ..] if ends.len() == 4 => {
                let [x, y, to_x, to_y] = numbers(ends)?;
                match navmesh.path(Vec3::new(x, y, 0.0), Vec3::new(to_x, to_y, 0.0)) {
                    Ok(points) => {
                        for point in points {
                            write!(out, " {} {}", point.x, point.y)?;
                        }
                    }
                    Err(reason) => write!(out, " none: {reason:?}")?,
                }
            }
            ["ray", ref ends @ ..] if ends.len() == 6 => {
                let [x, y, z, to_x, to_y, to_z] = numbers(ends)?;
                match world.first_hit(Vec3::new(x, y, z), Vec3::new(to_x, to_y, to_z)) {
                    Some(Hit { point, .. }) => {
                        write!(out, " hit {} {} {}", point.x, point.y, point.z)?;
                    }
                    None => write!(out, " miss")?,
                }
            }
            _ => return Err(format!("not a question: {line}").into()),
        }
        writeln!(out)?;
    }
    Ok(())
}

/// Asks both implementations the same questions, all over a small map: a few hundred meters wide.
fn compare(out: &mut impl Write, world: World) -> Outcome {
    let geometry = &world.geometry;
    let navmesh = mesh_of(world.navmesh, geometry)?;
    let grid = GridPaths::new(geometry, &navmesh.agent())?;
    let (rapier, brute_force) = (
        world.collisions,
        BruteForceCollisions::new(geometry.clone()),
    );
    let bounds = |axis: fn(&Vec3) -> f32| {
        let along = geometry.ground.vertices().iter().map(axis);
        along.fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), value| {
            (low.min(value), high.max(value))
        })
    };
    let ((west, east), (south, north)) = (bounds(|v| v.x), bounds(|v| v.y));
    let mut random = Random(4);
    let mut point = |height| {
        let x = west + (east - west) * random.share();
        Vec3::new(x, south + (north - south) * random.share(), height)
    };
    let (mut agreed, mut differ, mut longest) = (0, 0, 0.0_f32);
    for _ in 0..300 {
        let (from, to) = (point(0.0), point(0.0));
        match (navmesh.path(from, to), grid.path(from, to)) {
            (Ok(fast), Ok(slow)) => {
                agreed += 1;
                longest = longest.max(length(&fast) / length(&slow).max(1.0));
            }
            (fast, slow) if fast.as_ref().err() == slow.as_ref().err() => agreed += 1,
            (fast, slow) => {
                differ += 1;
                let (fast, slow) = (
                    fast.map(|path| length(&path)),
                    slow.map(|path| length(&path)),
                );
                writeln!(
                    out,
                    "{from:?} to {to:?}: {fast:?}, but {slow:?} on the grid"
                )?;
            }
        }
    }
    writeln!(
        out,
        "paths: {agreed} agree, {differ} differ, at most {longest:.3} times the length on the grid"
    )?;
    let (mut agreed, mut differ) = (0, 0);
    for _ in 0..3_000 {
        let (from, to) = (point(1.5), point(1.5));
        let distance = |world: &dyn Collisions| world.first_hit(from, to).map(|hit| hit.distance);
        let (fast, slow) = (distance(&rapier), distance(&brute_force));
        let same = match (fast, slow) {
            (Some(fast), Some(slow)) => (fast - slow).abs() < 0.05,
            (fast, slow) => fast == slow,
        };
        if same {
            agreed += 1;
        } else {
            differ += 1;
            writeln!(
                out,
                "ray from {from:?} to {to:?}: {fast:?}, but {slow:?} by brute force"
            )?;
        }
    }
    writeln!(out, "rays: {agreed} agree, {differ} differ")?;
    Ok(())
}

fn length(path: &[Vec3]) -> f32 {
    path.windows(2)
        .map(|ends| (ends[0].x - ends[1].x).hypot(ends[0].y - ends[1].y))
        .sum()
}

/// Times each question on its own, then hands over the answer.
fn time<Q, A>(questions: &[Q], ask: impl Fn(&Q) -> A, mut read: impl FnMut(A)) -> Vec<Duration> {
    questions
        .iter()
        .map(|question| {
            let start = now();
            let answer = ask(question);
            let time = start.elapsed();
            read(answer);
            time
        })
        .collect()
}

fn spread(mut times: Vec<Duration>) -> String {
    times.sort();
    let within = |percent: usize| times[(times.len() * percent / 100).saturating_sub(1)];
    format!(
        "{} asked, half under {:.1?}, 99% under {:.1?}, all under {:.1?}",
        times.len(),
        within(50),
        within(99),
        within(100)
    )
}

/// `SplitMix64`.
struct Random(u64);

impl Random {
    /// Between 0 and 1.
    fn share(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let bytes = (z ^ (z >> 31)).to_le_bytes();
        f32::from(u16::from_le_bytes([bytes[0], bytes[1]])) / f32::from(u16::MAX)
    }

    /// A point less than 2 km from the center of the city, and another one `meters` away from it.
    fn ends(&mut self, meters: f32, height: f32) -> (Vec3, Vec3) {
        let x = (self.share() - 0.5) * 4_000.0;
        let y = (self.share() - 0.5) * 4_000.0;
        let (sin, cos) = (self.share() * std::f32::consts::TAU).sin_cos();
        (
            Vec3::new(x, y, height),
            Vec3::new(x + meters * cos, y + meters * sin, height),
        )
    }
}
