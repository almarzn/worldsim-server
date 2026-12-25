//! How long a tick takes when a town of armed players fires without a pause.
//!
//! `cargo run --release -p worldsim-zone-server --example battle -- [PLAYERS CHARACTERS]...`

#![expect(
    clippy::print_stdout,
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "a measurement: it reads the real clock, prints, and stops at the first surprise"
)]

use std::{num::NonZeroUsize, time::Instant};

use worldsim_core::{EntityId, Shot, ShotNumber, Shots, StanceId, Tick, Vec3, Wish};
use worldsim_urban_rules::{STANCES, Urban};
use worldsim_zone_server::{Body, Figures, Input, Simulation, load_world};

const TICKS: u32 = 100;
const COOLDOWN: u32 = 5;

/// `SplitMix64`, from 0 to 1.
fn share(random: &mut u64) -> f32 {
    *random = random.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *random;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    let [low, high, ..] = (z ^ (z >> 31)).to_le_bytes();
    f32::from(u16::from_le_bytes([low, high])) / f32::from(u16::MAX)
}

fn measure(players: u32, characters: usize) {
    let body = Body::new(0.4, 1.8, 4.0).expect("a body");
    let threads = std::thread::available_parallelism().unwrap_or(NonZeroUsize::MIN);
    let world = load_world("test", body).expect("the test world");
    let mut simulation = Simulation::new(world, body, Tick(0))
        .on_threads(threads)
        .expect("threads")
        .inhabited(Box::new(Urban::new().expect("the urban rules")), characters);
    let armed = STANCES.iter().position(|&name| name == "armed");
    let armed = StanceId(u16::try_from(armed.expect("a name")).expect("a few names"));
    let mut random = 1;
    let mut sequence = 0;
    let mut inputs = |simulation: &Simulation, firing: bool| -> Vec<Input> {
        sequence += 1;
        (0..players)
            .map(|player| {
                let turn = share(&mut random) * std::f32::consts::TAU;
                // Any place of the square, so that most lines cross many cells.
                let at = Vec3::new(
                    200.0 * share(&mut random) - 100.0,
                    200.0 * share(&mut random) - 100.0,
                    1.2,
                );
                let shot = (firing && (sequence + player) % COOLDOWN == 0).then(|| Shot {
                    number: ShotNumber(sequence),
                    seen: Tick(simulation.tick().0.saturating_sub(u64::from(player % 5))),
                    at,
                });
                Input {
                    entity: EntityId(player.into()),
                    connection: 1,
                    sequence,
                    seen: simulation.tick(),
                    wish: Wish::new(turn.cos(), turn.sin())
                        .unwrap_or_default()
                        .with_stance(armed),
                    shots: Shots::new(shot).expect("one shot"),
                    board: None,
                    motion: None,
                }
            })
            .collect()
    };
    // At most 200 enter per tick.
    for _ in 0..players / 200 + 20 {
        let inputs = inputs(&simulation, false);
        simulation.step(Tick(0), &inputs);
    }
    println!(
        "{players} players and {characters} characters asked, {} in the world",
        simulation.walkers().len()
    );
    for firing in [false, true] {
        let mut figures = Figures::default();
        let mut hits = 0;
        for _ in 0..TICKS {
            let inputs = inputs(&simulation, firing);
            let began = Instant::now();
            simulation.step(Tick(0), &inputs);
            figures.add(began.elapsed());
            hits += simulation.harms().len();
        }
        let up = simulation
            .walkers()
            .filter(|walker| walker.state.health.percent() > 0)
            .count();
        println!(
            "  {:<8} {}, {hits} hits, {up} up at the end",
            if firing { "firing" } else { "armed" },
            figures.take().expect("ticks")
        );
    }
}

fn main() {
    let sizes: Vec<u32> = std::env::args()
        .skip(1)
        .filter_map(|size| size.parse().ok())
        .collect();
    let sizes = if sizes.is_empty() {
        vec![1000, 1000, 5000, 5000]
    } else {
        sizes
    };
    for size in sizes.as_chunks::<2>().0 {
        measure(size[0], size[1] as usize);
    }
}
