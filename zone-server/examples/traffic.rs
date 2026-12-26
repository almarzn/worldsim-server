//! How long one tick takes with many rides on a made-up grid, one per 60 m of street, with as many players standing
//! beside the streets, so that every ride looks out for someone.
//!
//! `cargo run --release -p worldsim-zone-server --example traffic [-- [--ticks N] [RIDES..]]`
//!
//! Two runs with the same options print the same digest of the states, unless the traffic has changed.

#![expect(
    clippy::print_stdout,
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "a measurement: it reads the real clock, prints, and stops at the first surprise"
)]

#[path = "../tests/common/grid.rs"]
mod grid;

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    time::Instant,
};

use worldsim_core::{EntityId, Shots, Tick, Vec3, Wish};
use worldsim_zone_server::{Body, FIRST_RIDE, Figures, Input, Simulation, load_world};

/// Ticks measured, after as many to warm up: traffic takes a while to queue.
const TICKS: u32 = 1200;
/// Meters between two junctions.
const BLOCK: f32 = 120.0;
/// How far beside the middle of a lane the players stand, in meters.
const BESIDE: f32 = 4.0;

/// The same for the same states, bit for bit.
fn digest(simulation: &Simulation) -> u64 {
    let mut hasher = DefaultHasher::new();
    for walker in simulation.walkers() {
        let state = walker.state;
        state.id.hash(&mut hasher);
        for v in [state.position, state.velocity] {
            [v.x, v.y, v.z].map(f32::to_bits).hash(&mut hasher);
        }
        state.heading.to_bits().hash(&mut hasher);
    }
    hasher.finish()
}

fn measure(rides: usize, ticks: u32) {
    // The smallest grid with room for them.
    let (across, lanes) = (4..200)
        .step_by(2)
        .map(|across| (across, grid::grid(across, &[BLOCK])))
        .find(|(_, lanes)| grid::street_length(lanes) >= 60.0 * as_number(rides))
        .expect("a grid large enough");
    let beside: Vec<Vec3> = lanes
        .iter()
        .filter(|lane| !lane.is_turn())
        .flat_map(|lane| {
            [0.2, 0.5, 0.8].map(|share| {
                let at = lane.at(share * lane.length());
                Vec3::new(at.x + BESIDE, at.y + BESIDE, at.z)
            })
        })
        .take(rides)
        .collect();
    let body = Body::new(0.4, 1.8, 4.0).expect("a body");
    let world = load_world("test", body).expect("the test world");
    let began = Instant::now();
    let mut simulation = Simulation::new(world, body, Tick(0))
        .inhabited(Box::new(grid::Roads), 0)
        .with_traffic(lanes, rides);
    println!(
        "{rides} rides asked, {} placed in {:.1?} on {across} streets each way, {} players beside them",
        simulation.rides(),
        began.elapsed(),
        beside.len()
    );

    let mut figures = Figures::default();
    let mut inputs: Vec<Input> = (0..)
        .zip(&beside)
        .map(|(entity, _)| Input {
            entity: EntityId(entity),
            connection: 1,
            sequence: 0,
            seen: Tick(0),
            wish: Wish::STAY,
            shots: Shots::NONE,
            board: None,
            motion: None,
        })
        .collect();
    for (input, &at) in inputs.iter().zip(&beside) {
        simulation.enter(input, at);
    }
    let mut total = 0.0;
    for tick in 1..=2 * ticks {
        for input in &mut inputs {
            input.sequence = tick;
        }
        let began = Instant::now();
        simulation.step(Tick(0), &inputs);
        let took = began.elapsed();
        if tick > ticks {
            figures.add(took);
            total += took.as_secs_f64();
        }
    }
    let moving = simulation
        .walkers()
        .filter(|walker| walker.state.id.0 >= FIRST_RIDE)
        .filter(|walker| walker.state.velocity.x.hypot(walker.state.velocity.y) > 1.0)
        .count();
    println!(
        "  {}, mean {:.3} ms, {moving} rides moving at the end, digest {:016x}",
        figures.take().expect("ticks"),
        total * 1000.0 / f64::from(ticks),
        digest(&simulation)
    );
}

#[expect(clippy::cast_precision_loss, reason = "a few thousand")]
fn as_number(rides: usize) -> f32 {
    rides as f32
}

fn main() {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    let mut ticks = TICKS;
    if arguments.first().is_some_and(|first| first == "--ticks") {
        arguments.remove(0);
        ticks = arguments.remove(0).parse().expect("a number of ticks");
    }
    let sizes: Vec<usize> = arguments
        .iter()
        .map(|size| size.parse().expect("a number of rides"))
        .collect();
    let sizes = if sizes.is_empty() {
        vec![500, 2_000, 5_000]
    } else {
        sizes
    };
    for rides in sizes {
        measure(rides, ticks);
    }
}
