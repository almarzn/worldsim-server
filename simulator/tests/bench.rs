//! The harness finds the faults that it is made for, and blames nobody when there are none.

#![expect(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    reason = "test helpers, with small and exact numbers"
)]

use std::{collections::BTreeMap, net::SocketAddr, thread, time::Duration};

use worldsim_bus::{Faults, MemoryNetwork, Place};
use worldsim_core::{
    EntityId, EntityState, Health, KindId, Lean, StanceId, Tick, Vec3, Wish, ZoneId,
};
use worldsim_network::{Datagrams, Faults as NoFaults, MemoryNetwork as Network};
use worldsim_simulator::bench::{
    Act, Course, Drive, Driven, Event, Heard, Judge, Limits, Link, Pace, Pattern, Quality,
    ReadError, Recorder, Recording, Report, Scene, Spread, Traffic, Truth, Watch, ZoneTraffic,
    open_ground, probes, replay_zone,
};
use worldsim_world_messages::Timestamp;
use worldsim_zone_server::{Body, Simulation};

const VISIBLE: f64 = 0.25;

fn ms(milliseconds: u64) -> Duration {
    Duration::from_millis(milliseconds)
}

fn pattern(players: u32, seconds: u64) -> Recording {
    Pattern {
        players,
        lasts: Duration::from_secs(seconds),
        arrive_within: Duration::from_secs(2),
        stays: Duration::from_secs(8),
        radius: 40.0,
        drift: 0.0,
        top_speed: 4.0,
        seed: 3,
    }
    .recording()
    .unwrap()
}

// ---- Recordings ----

#[test]
fn a_recording_is_the_same_after_a_file() {
    let recording = pattern(20, 30);
    let mut file = Vec::new();
    recording.write(&mut file).unwrap();
    let read = Recording::read(file.as_slice()).unwrap();
    assert_eq!(read, recording);
}

#[test]
fn a_file_that_makes_no_sense_is_refused() {
    let read = |text: &str| Recording::read(text.as_bytes());
    let header = r#"{"worldsim_recording":1}"#;
    assert!(matches!(read(""), Err(ReadError::Header)));
    assert!(matches!(read("[0,0,\"arrives\"]"), Err(ReadError::Header)));
    let line = |line: &str| read(&format!("{header}\n[0,0,\"arrives\"]\n{line}\n"));
    assert!(line(r#"[5,0,{"wishes":[1,0]}]"#).is_ok());
    assert!(matches!(line("[5,0,\"flies\"]"), Err(ReadError::Line(3))));
    assert!(matches!(
        line(r#"[5,1,{"wishes":[1,0]}]"#),
        Err(ReadError::Order(_))
    ));
    assert!(matches!(
        line("[5,0,\"arrives\"]"),
        Err(ReadError::Order(_))
    ));
}

#[test]
fn a_scale_keeps_that_part_of_the_players() {
    let recording = pattern(100, 10);
    let players = |recording: &Recording| {
        let arrive = |event: &&Event| event.act == Act::Arrives;
        let mut players: Vec<u32> = recording
            .events()
            .iter()
            .filter(arrive)
            .map(|event| event.player)
            .collect();
        players.sort_unstable();
        players.dedup();
        players
    };
    for (scale, count) in [(0.0, 0), (0.5, 50), (1.0, 100), (2.5, 250)] {
        let scaled = recording.scaled(scale);
        assert_eq!(players(&scaled), (0..count).collect::<Vec<_>>(), "{scale}");
        // It still is a recording.
        assert_eq!(Recording::new(scaled.events().to_vec()).unwrap(), scaled);
    }
    assert_eq!(recording.scaled(1.0), recording);
}

#[test]
fn what_a_zone_hears_gives_the_crowd_back() {
    let recording = pattern(10, 30);
    // As clients do: the wish of the moment, 20 times per second.
    let mut recorder = Recorder::default();
    let mut there: BTreeMap<u32, Wish> = BTreeMap::new();
    let mut visits = BTreeMap::new();
    let mut events = recording.events().iter().peekable();
    for step in 0..=700_u32 {
        let now = ms(50) * step;
        while let Some(event) = events.next_if(|event| event.at <= now) {
            match event.act {
                Act::Arrives => {
                    // Each visit is another connection.
                    *visits.entry(event.player).or_insert(0_u64) += 1;
                    there.insert(event.player, Wish::STAY);
                }
                Act::Wishes(wish) => {
                    there.insert(event.player, wish);
                }
                Act::Leaves => {
                    there.remove(&event.player);
                }
            }
        }
        for (&player, &wish) in &there {
            let entity = EntityId(5000 - u64::from(player));
            recorder.hear(now, entity, (visits[&player], step + 1), wish);
            // A copy that comes late changes nothing.
            recorder.hear(
                now,
                entity,
                (visits[&player], step),
                Wish::new(1.0, 1.0).unwrap(),
            );
        }
    }
    let heard = recorder.finish().unwrap();
    let wishes = |recording: &Recording| {
        let mut wishes: Vec<(u32, u32)> = recording
            .events()
            .iter()
            .filter_map(|event| match event.act {
                Act::Wishes(wish) if wish != Wish::STAY => {
                    Some((wish.east().to_bits(), wish.north().to_bits()))
                }
                Act::Arrives | Act::Wishes(_) | Act::Leaves => None,
            })
            .collect();
        wishes.sort_unstable();
        wishes
    };
    let (heard_wishes, sent) = (wishes(&heard), wishes(&recording));
    assert!(heard_wishes.len() * 100 >= sent.len() * 95);
    assert!(heard_wishes.iter().all(|wish| sent.contains(wish)));
    let arrivals = |recording: &Recording| {
        let events = recording.events().iter();
        events.filter(|event| event.act == Act::Arrives).count()
    };
    assert_eq!(arrivals(&heard), arrivals(&recording));
    let most = recording.most_players();
    assert!((most - 1..=most + 1).contains(&heard.most_players()));
}

// ---- Connections ----

fn through(quality: Quality, count: u64, size: usize, every: Duration) -> Vec<Duration> {
    let network = Network::new(1, NoFaults::NONE);
    let [near, far] = [1, 2].map(|port| SocketAddr::from(([127, 0, 0, 1], port)));
    let mut link = Link::new(network.socket(near), quality, 9);
    let mut other = network.socket(far);
    let mut took = Vec::new();
    for step in 0..20_000_u64 {
        let now = ms(step);
        network.advance(now);
        link.advance(now);
        let number = u64::try_from(now.as_micros() / every.as_micros()).unwrap();
        if now == every * u32::try_from(number).unwrap() && number < count {
            let mut payload = vec![0; size];
            payload[..8].copy_from_slice(&step.to_le_bytes());
            link.send(far, &payload);
        }
        network.advance(now);
        while let Some((_, payload)) = other.receive() {
            let sent = u64::from_le_bytes(*payload.first_chunk().unwrap());
            took.push(now.checked_sub(ms(sent)).unwrap());
        }
    }
    took
}

#[test]
fn a_connection_delays_and_loses_what_it_says() {
    let quality = Quality {
        delay: ms(40),
        jitter: ms(20),
        lost: 10,
        bytes_per_second: None,
    };
    let took = through(quality, 1000, 100, ms(10));
    assert!((860..=940).contains(&took.len()), "{}", took.len());
    assert!(took.iter().all(|took| (ms(40)..=ms(61)).contains(took)));
    let (least, most) = (took.iter().min().unwrap(), took.iter().max().unwrap());
    assert!(*least < ms(44) && *most > ms(56), "{least:?} {most:?}");
}

#[test]
fn a_full_connection_makes_wait_then_drops() {
    let quality = Quality {
        delay: ms(0),
        jitter: ms(0),
        lost: 0,
        bytes_per_second: Some(10_000),
    };
    // Twice what fits.
    let took = through(quality, 1000, 200, ms(10));
    assert!((480..=530).contains(&took.len()), "{}", took.len());
    assert!(took.iter().max().unwrap() <= &ms(275));
    // Half of what fits.
    let took = through(quality, 100, 200, ms(40));
    assert_eq!(took.len(), 100);
    assert!(took.iter().all(|took| *took <= ms(21)));
}

// ---- The judge ----

const WATCHER: EntityId = EntityId(1);
const RUNNER: EntityId = EntityId(2);
const SPEED: f64 = 6.0;

/// A runner goes east at [`SPEED`] for 10 s, and `drawn` says where the picture of each instant has it.
fn watch(drawn: impl Fn(u64, f64) -> Option<f64>) -> Report {
    let mut truth = Truth::default();
    let mut judge = Judge::new(VISIBLE);
    for time in 0..11_000 {
        let now = ms(time);
        if time.is_multiple_of(50) {
            for (id, x, speed) in [
                (WATCHER, 0.0, 0.0),
                (RUNNER, SPEED * now.as_secs_f64(), SPEED),
            ] {
                #[expect(clippy::cast_possible_truncation, reason = "a few meters")]
                let state = EntityState {
                    id,
                    kind: KindId::default(),
                    stance: StanceId::default(),
                    health: Health::FULL,
                    position: Vec3::new(x as f32, 0.0, 0.0),
                    velocity: Vec3::new(speed as f32, 0.0, 0.0),
                    heading: 0.0,
                    lean: Lean::default(),
                    aboard: None,
                };
                truth.note(Tick(time / 50), &state);
            }
        }
        if time < 10_000 && time.is_multiple_of(16) && time >= 200 {
            let at = time - 100;
            let real = SPEED * at as f64 / 1000.0;
            let runner = drawn(time, real).map(|x| (RUNNER, [x, 0.0]));
            judge.picture(now, WATCHER, at as f64, runner.into_iter().collect());
        }
        judge.settle(now, &truth);
    }
    judge.leave(ms(10_000), WATCHER);
    judge.report(&truth)
}

#[test]
fn a_constant_speed_seen_as_such_passes() {
    let report = watch(|_, real| Some(real));
    let runner = &report.movements[&Pace::Slow];
    assert_eq!((runner.jumps, runner.freezes.count()), (0, 0));
    assert!(runner.watched > 9.0);
    assert!(runner.error.most() < 0.001, "{report}");
    assert!(runner.jitter.most() < 0.01, "{report}");
    assert_eq!((report.vanished, report.unjudged), (0, 0));
    assert!(report.passes(&Limits::default()));
}

#[test]
fn a_jump_is_found_with_its_size() {
    // From the middle on, 2 m too far.
    let report = watch(|time, real| Some(if time < 5000 { real } else { real + 2.0 }));
    let runner = &report.movements[&Pace::Slow];
    assert_eq!(runner.jumps, 1);
    assert!((runner.jump.most() - 2.0).abs() < 0.01, "{report}");
    assert!((runner.error.most() - 2.0).abs() < 0.01, "{report}");
    assert!(!report.passes(&Limits::default()));
}

#[test]
fn a_jump_backward_is_found_too() {
    let report = watch(|time, real| Some(if time < 5000 { real } else { real - 2.0 }));
    assert_eq!(report.movements[&Pace::Slow].jumps, 1);
}

#[test]
fn a_freeze_is_found_with_its_length_and_the_jump_that_ends_it() {
    let stuck = SPEED * 4.9;
    let report = watch(|time, real| {
        Some(if (5000..5500).contains(&time) {
            stuck
        } else {
            real
        })
    });
    let runner = &report.movements[&Pace::Slow];
    assert_eq!(runner.freezes.count(), 1, "{report}");
    assert!((0.45..=0.5).contains(&runner.freezes.most()), "{report}");
    assert_eq!(runner.jumps, 1);
}

#[test]
fn an_entity_that_never_moves_again_fails() {
    // It stops as it leaves the watcher's sight, without a jump to end it.
    let report = watch(|time, real| Some(if time < 5000 { real } else { SPEED * 4.9 }));
    assert_eq!(report.movements[&Pace::Slow].jumps, 0);
    assert!(!report.passes(&Limits::default()), "{report}");
}

#[test]
fn a_step_backward_is_a_jump_even_as_long_as_a_step_forward() {
    let back = |time: u64| {
        if time.is_multiple_of(2000) {
            0.192
        } else {
            0.0
        }
    };
    let report = watch(|time, real| Some(real - back(time)));
    let runner = &report.movements[&Pace::Slow];
    assert!((runner.jump.most() - 0.192).abs() < 0.01, "{report}");
}

#[test]
fn what_happens_just_before_a_watcher_leaves_is_judged() {
    let report = watch(|time, real| Some(if time < 9700 { real } else { real + 2.0 }));
    assert_eq!(report.movements[&Pace::Slow].jumps, 1);
}

#[test]
fn someone_near_who_is_never_drawn_is_missing() {
    let report = watch(|_, _| None);
    // Under 50 m for 8 s.
    assert!((6..=8).contains(&report.missing), "{report}");
    assert_eq!(report.missing, report.near);
    assert_eq!(watch(|_, real| Some(real)).missing, 0);
}

#[test]
fn an_input_that_counts_late_fails() {
    let mut judge = Judge::new(VISIBLE);
    judge.answer(ms(90));
    judge.answer(ms(800));
    let late = judge.report(&Truth::default());
    let mut moving = watch(|_, real| Some(real));
    assert!(moving.passes(&Limits::default()));
    moving.merge(&late);
    assert!(!moving.passes(&Limits::default()), "{moving}");
}

#[test]
fn a_world_that_stops_fails() {
    let mut judge = Judge::new(VISIBLE);
    for time in [0, 50, 100] {
        judge.state(ms(time), WATCHER, time as f64);
    }
    judge.leave(ms(3100), WATCHER);
    let report = judge.report(&Truth::default());
    assert!(report.silence.most() > 2999.0);
    let mut moving = watch(|_, real| Some(real));
    assert!(moving.passes(&Limits::default()));
    moving.merge(&report);
    assert!(!moving.passes(&Limits::default()));
}

#[test]
fn an_uneven_speed_is_jitter_and_not_a_jump() {
    // 1.5 cm to and fro, on steps of 9.6 cm.
    let report = watch(|time, real| {
        let off = if (time / 16).is_multiple_of(2) {
            0.015
        } else {
            0.0
        };
        Some(real + off)
    });
    let runner = &report.movements[&Pace::Slow];
    assert_eq!((runner.jumps, runner.freezes.count()), (0, 0));
    assert_eq!(runner.jump.most(), 0.0);
    assert!((0.85..=1.0).contains(&runner.jitter.percentile(50)));
}

#[test]
fn someone_near_who_leaves_the_screen_alone_has_vanished() {
    // At 5 s, 29 m away. At 9 s it is 53 m away, and nobody misses it.
    let blinks = |from: u64| {
        watch(move |time, real| (!(from..from + 300).contains(&time)).then_some(real)).vanished
    };
    assert_eq!((blinks(5000), blinks(9000)), (1, 0));
}

#[test]
fn nobody_is_blamed_for_what_the_server_does() {
    // A player comes back, and the server puts it 20 m further, standing.
    let mut truth = Truth::default();
    let mut judge = Judge::new(VISIBLE);
    let x_at = |tick: u64| if tick < 40 { 0.0 } else { 20.0 };
    for time in 0..5000 {
        let now = ms(time);
        // Between the two places, the world is without it for a tick.
        if time.is_multiple_of(50) && time != 1950 {
            let state = EntityState {
                id: RUNNER,
                kind: KindId::default(),
                stance: StanceId::default(),
                health: Health::FULL,
                position: Vec3::new(x_at(time / 50), 0.0, 0.0),
                velocity: Vec3::default(),
                heading: 0.0,
                lean: Lean::default(),
                aboard: None,
            };
            truth.note(Tick(time / 50), &state);
        }
        if (200..4000).contains(&time) && time.is_multiple_of(16) {
            let at = time - 100;
            let entities = vec![(RUNNER, [f64::from(x_at(at / 50)), 0.0])];
            judge.picture(now, WATCHER, at as f64, entities);
        }
        judge.settle(now, &truth);
    }
    let report = judge.report(&truth);
    assert_eq!(
        report.movements.keys().collect::<Vec<_>>(),
        [&Pace::Standing]
    );
    assert_eq!(report.movements[&Pace::Standing].jump.most(), 0.0);
    assert!((1..=10).contains(&report.unjudged), "{report}");
    // Nothing moved, so nothing is proven.
    assert!(!report.passes(&Limits::default()));
}

#[test]
fn percentiles_are_right_within_2_percent() {
    let mut spread = Spread::default();
    assert_eq!(spread.percentile(99), 0.0);
    for value in (1..=1000).rev() {
        spread.add(f64::from(value));
    }
    for (percent, value) in [(1, 10.0), (50, 500.0), (99, 990.0), (100, 1000.0)] {
        let found = spread.percentile(percent);
        assert!((value..=value * 1.021).contains(&found), "{found}");
    }
    let mut both = spread.clone();
    both.merge(&spread);
    assert_eq!(both.count(), 2000);
    assert_eq!(both.percentile(50), spread.percentile(50));
}

// ---- The real programs on a simulated network ----

fn scene(quality: Quality, seconds: u64) -> Report {
    let recording = probes(&[0.0, 4.0, 30.0], 30.0, 100.0, Duration::from_secs(seconds)).unwrap();
    let scene = Scene {
        recording: &recording,
        quality,
        watch: Watch {
            players: 3,
            visible: VISIBLE,
        },
        body: Body::new(0.4, 1.8, 30.0).unwrap(),
        seconds,
        seed: 5,
    };
    scene.run(open_ground())
}

#[test]
fn on_a_perfect_connection_a_constant_speed_stays_one() {
    let report = scene(Quality::PERFECT, 8);
    assert!(report.passes(&Limits::default()), "{report}");
    for pace in [Pace::Standing, Pace::Slow, Pace::Fast] {
        let movement = &report.movements[&pace];
        // Two others in sight of each.
        assert!(movement.watched > 13.5, "{report}");
        assert_eq!((movement.jumps, movement.freezes.count()), (0, 0));
        // Positions are rounded to 1 cm on the network.
        assert!(movement.error.most() < 0.02, "{report}");
        assert!(movement.jitter.most() < 0.5, "{report}");
    }
}

#[test]
fn a_poor_connection_is_found_out() {
    let report = scene(Quality::named("poor").unwrap(), 20);
    assert!(!report.passes(&Limits::default()), "{report}");
    assert!(report.movements[&Pace::Fast].jumps > 0);
    assert!(report.arrival_jitter.percentile(99) > 40.0);
}

#[test]
fn the_same_scene_gives_the_same_report() {
    let quality = Quality::named("mobile").unwrap();
    assert_eq!(scene(quality, 5), scene(quality, 5));
}

/// The screen here is a copy of the rule of the page. If the page changes, so must the copy.
#[test]
fn the_page_and_the_harness_draw_by_the_same_rule() {
    let page = include_str!("../src/play/page/app.js");
    let screen = include_str!("../src/bench/screen.rs");
    for (name, value) in [
        ("BEHIND_MS", 100),
        ("EXTRAPOLATE_MS", 300),
        ("FADE_MS", 100),
        ("SNAP_M", 4),
        ("MOST_LEAD_MS", 200),
        ("LEAD_SETTLES_MS", 1000),
    ] {
        assert!(page.contains(&format!("const {name} = {value};")), "{name}");
        assert!(
            screen.contains(&format!("const {name}: f64 = {value}.0;")),
            "{name}"
        );
    }
    assert!(page.contains("const LEAD_CHANGES = 0.3;"));
    assert!(screen.contains("const LEAD_CHANGES: f64 = 0.3;"));
    // The clock, then the place between two states.
    for rule in [
        "if (clock === null || offset > clock || clock - offset > 1000) clock = offset;",
        "else clock += (offset - clock) * 0.05;",
        "if (samples.length > 8) samples.shift();",
        "const seconds = Math.min(at - newest.at, EXTRAPOLATE_MS) / 1000;",
        "const share = (at - a.at) / (b.at - a.at);",
        // Only one who drives sees the cars elsewhere.
        "place(other, time, time + clock + drawnAt(other));",
        "return names.kinds[other.kind] === \"car\" ? leads : -BEHIND_MS;",
        "let leads = -BEHIND_MS;",
        "const goal = wheel ? Math.min(MOST_LEAD_MS, state?.age ?? 0) : -BEHIND_MS;",
        // The gap that fades.
        "const left = Math.exp(-(now - other.since) / FADE_MS);",
        "const covers = (Math.max(...speeds) * EXTRAPOLATE_MS) / 1000;",
        "if (drawn && shows !== null && (fresh || shows !== shown)) keep(other, now, shows, drawn);",
        "other.gap = Math.hypot(gap.x, gap.y) <= SNAP_M + covers ? gap : NO_GAP;",
    ] {
        assert!(page.contains(rule), "the page no longer has: {rule}");
    }
}

// ---- At the wheel, with a physics engine in each client ----

fn drive(course: Course, link: &str, drivers: u16) -> Driven {
    drive_from(1, course, link, drivers)
}

fn drive_from(seed: u64, course: Course, link: &str, drivers: u16) -> Driven {
    let drive = Drive {
        course,
        quality: Quality::named(link).unwrap(),
        drivers,
        traffic: 0,
        seconds: 20,
        seed,
    };
    drive.run(|| Duration::ZERO).unwrap().0
}

#[test]
fn whoever_drives_alone_is_never_put_back_even_on_a_poor_connection() {
    for (name, course) in Course::NAMED {
        let driven = drive(course, "poor", 1);
        assert!(
            driven.driven > 15.0 && driven.speed.most() > 20.0,
            "{name}: {driven}"
        );
        assert_eq!(driven.refusals_per_minute(), 0.0, "{name}: {driven}");
        assert_eq!(driven.crashes, 0, "{name}: {driven}");
        // The zone goes on at the last velocity while a motion is late.
        // It also keeps every ride on the ground, and the engine does not.
        let most = if course == Course::Jumps { 1.6 } else { 1.0 };
        assert!(driven.gap.most() < most, "{name}: {driven}");
    }
}

#[test]
fn the_zone_decides_the_crashes_that_a_physics_engine_feels() {
    for link in ["perfect", "mobile"] {
        // One run has about 35 crashes, too few to tell 4% from 10%, and the sines differ from one machine to another.
        let runs: Vec<Driven> = thread::scope(|scope| {
            let runs: Vec<_> = (1..=4)
                .map(|seed| scope.spawn(move || drive_from(seed, Course::Crashes, link, 8)))
                .collect();
            runs.into_iter().map(|run| run.join().unwrap()).collect()
        });
        for driven in &runs {
            assert!(driven.refusals_per_minute() < 3.0, "{link}: {driven}");
        }
        let felt: usize = runs.iter().map(|driven| driven.felt).sum();
        let unanswered: usize = runs.iter().map(|driven| driven.unanswered).sum();
        assert!(felt >= 80, "{link}: {felt} felt");
        assert!(
            unanswered * 10 <= felt,
            "{link}: {unanswered} of {felt} not decided"
        );
    }
}

#[test]
fn the_same_drive_gives_the_same_report() {
    let once = || drive(Course::Crashes, "mobile", 4);
    assert_eq!(once(), once());
}

// ---- One zone alone ----

#[test]
fn a_zone_does_the_same_with_the_same_recording() {
    let replay = |recording: &Recording| {
        let mut time = Duration::ZERO;
        let clock = || {
            time += ms(1);
            time
        };
        let body = Body::new(0.4, 1.8, 4.0).unwrap();
        let simulation = Simulation::new(open_ground(), body, Tick(0));
        replay_zone(recording, simulation, clock).unwrap()
    };
    let recording = pattern(30, 10);
    let first = replay(&recording);
    assert_eq!(first, replay(&recording));
    assert_eq!(first.times.median, ms(1));
    assert_eq!(first.times.ticks, 200);
    assert_eq!(first.most_entities, 30);
    assert_ne!(
        first.fingerprint,
        replay(&recording.scaled(0.5)).fingerprint
    );
}

// ---- Between zones ----

fn traffic(lost: u8) -> Heard {
    let faults = Faults {
        lost,
        repeated: 5,
        longest_delay: 3,
    };
    let network = MemoryNetwork::new(4, faults, Timestamp(0));
    let traffic = Traffic {
        hits: 0.5,
        ..Traffic::of(400, 4)
    };
    let layout = traffic.layout().unwrap();
    let mut zones: Vec<_> = (0..u32::from(traffic.zones))
        .map(|zone| {
            let bus = network.zone(Place::Zone(ZoneId(zone)));
            ZoneTraffic::new(bus, ZoneId(zone), &layout, traffic, Duration::ZERO)
        })
        .collect();
    for step in 0..2000 {
        let now = ms(step * 10);
        network.advance(Timestamp(step * 10));
        for zone in &mut zones {
            zone.update(now, step < 1000).unwrap();
        }
    }
    let mut all = Heard::default();
    for zone in zones {
        assert_eq!(zone.unanswered(), 0);
        all.merge(&zone.heard());
    }
    all
}

#[test]
fn the_traffic_between_zones_counts_what_is_lost() {
    let heard = traffic(20);
    // 4 zones, 20 ticks per second for 10 s, and the 3 others are neighbors.
    assert_eq!(heard.ghosts_sent, 4 * 200 * 3);
    assert!(heard.ghosts.count() < heard.ghosts_sent * 95 / 100);
    // 0.5 hits for each player and second, and the handovers on top.
    assert!((1990..=2020).contains(&heard.must_arrive_sent));
    assert_eq!(heard.must_arrive.count(), heard.must_arrive_sent);
    assert!(heard.repeated > 0);
}
